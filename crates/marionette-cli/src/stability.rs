//! `marionette stability`: writes the reports of the `stability_run` operation to files.

use marionette_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::path::Path;

fn write_file(path: &Path, text: &str) -> Result<(), Errors> {
    // Crash-safe, so a job killed here still leaves a whole report (decision 0077).
    marionette_host::write_replacing(path, text.as_bytes(), None)
        .map(|_| ())
        .map_err(|e| {
            Errors::from(Diagnostic::error(
                marionette_core::error::codes::IO_WRITE,
                format!("cannot write {}: {e}", path.display()),
            ))
        })
}

/// Writes `report.json`, and per failed mode a crash report and its input as a replayable
/// events file. Returns the result with `command`, `report_dir` and the written files.
pub fn write(out: &str, mut v: Value) -> Result<Value, Errors> {
    let dir = Path::new(out);
    std::fs::create_dir_all(dir).map_err(|e| {
        Errors::from(Diagnostic::error(
            marionette_core::error::codes::IO_WRITE,
            format!("cannot create {out}: {e}"),
        ))
    })?;
    let mut files = Vec::new();
    for r in v["results"].as_array_mut().into_iter().flatten() {
        if r["passed"] == true {
            continue;
        }
        let stem = format!(
            "{}-seed{}",
            r["mode"].as_str().unwrap_or("mode"),
            r["seed"].as_u64().unwrap_or(0)
        );
        if let Some(events) = r.get("input_events").cloned().filter(|e| !e.is_null()) {
            let name = format!("{stem}.inputs.json");
            let file = json!({ "format": "marionette.input-events", "version": 1, "events": events });
            write_file(
                &dir.join(&name),
                &(serde_json::to_string_pretty(&file).unwrap_or_default() + "\n"),
            )?;
            r["input_file"] = json!(format!("{out}/{name}"));
            files.push(format!("{out}/{name}"));
        }
        let name = format!("{stem}.crash.json");
        write_file(
            &dir.join(&name),
            &(serde_json::to_string_pretty(r).unwrap_or_default() + "\n"),
        )?;
        files.push(format!("{out}/{name}"));
    }
    // The summary report keeps everything except the (possibly long) input lists.
    let mut summary = v.clone();
    for r in summary["results"].as_array_mut().into_iter().flatten() {
        if let Some(o) = r.as_object_mut() {
            o.remove("input_events");
        }
    }
    write_file(
        &dir.join("report.json"),
        &(serde_json::to_string_pretty(&summary).unwrap_or_default() + "\n"),
    )?;
    files.insert(0, format!("{out}/report.json"));
    let mut result = json!({ "ok": true, "command": "stability", "report_dir": out, "files": files });
    if let (Value::Object(o), Value::Object(m)) = (&mut result, summary) {
        o.extend(m);
    }
    Ok(result)
}

fn io_error(message: String) -> Errors {
    Errors::from(Diagnostic::error(
        marionette_core::error::codes::IO_WRITE,
        message,
    ))
}

/// Finds every `report.json` below `dir`, in name order.
fn find_reports(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            find_reports(&p, found);
        } else if p.file_name().is_some_and(|n| n == "report.json") {
            found.push(p);
        }
    }
}

/// Joins shard reports into one table (`summary`) and, when red, the nightly issue text
/// (`issue`). Red means a failed run, a report whose job never finished (`finished: false`),
/// an unreadable report, or fewer reports than `expect`. A run that the time limit kept from
/// starting is listed as rotated out and is not red: the rotation brings it first on a later
/// night (docs/ai/STABILITY.md). Names in the text are mode names and runner labels only.
pub fn join(
    dir: &str,
    summary: Option<&str>,
    issue: Option<&str>,
    expect: Option<usize>,
    title: &str,
) -> Result<Value, Errors> {
    let mut paths = Vec::new();
    find_reports(Path::new(dir), &mut paths);
    let (mut ran, mut passed_runs) = (0usize, 0usize);
    let mut table = String::from(
        "| Report | Shard | Runs | Failed | Rotated out | State |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    let (mut problems, mut failing, mut rotated) = (Vec::new(), Vec::new(), Vec::new());
    // (seconds, text) of every run, for the slowest-runs table that tunes the shard sizes.
    let mut timings: Vec<(f64, String)> = Vec::new();
    for p in &paths {
        let label = p
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("report")
            .to_string();
        let parsed: Option<Value> = std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let Some(v) = parsed else {
            table.push_str(&format!("| {label} | - | - | - | - | unreadable |\n"));
            problems.push(format!("`{label}`: the report cannot be read."));
            continue;
        };
        let results = v["results"].as_array().cloned().unwrap_or_default();
        let skipped = v["skipped"].as_array().cloned().unwrap_or_default();
        let failed: Vec<&Value> = results.iter().filter(|r| r["passed"] != true).collect();
        let finished = v["finished"] == true;
        ran += results.len();
        passed_runs += results.len() - failed.len();
        let state = if !finished {
            problems.push(format!(
                "`{label}`: the job did not finish (cancelled or killed after {} runs).",
                results.len()
            ));
            "NOT FINISHED"
        } else if !failed.is_empty() {
            "FAILED"
        } else if !skipped.is_empty() {
            "ok, some rotated out"
        } else {
            "ok"
        };
        table.push_str(&format!(
            "| {label} | {} | {} | {} | {} | {state} |\n",
            v["shard"].as_str().unwrap_or("-"),
            results.len(),
            failed.len(),
            skipped.len()
        ));
        for r in &results {
            timings.push((
                r["seconds"].as_f64().unwrap_or(0.0),
                format!(
                    "| {} | {} | {} | {} |",
                    r["mode"].as_str().unwrap_or(""),
                    r["seed"],
                    r["ticks"],
                    label
                ),
            ));
        }
        for r in failed {
            let kinds: Vec<&str> = r["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f["kind"].as_str())
                .collect();
            failing.push(format!(
                "- `{}` seed {} on `{label}`: {}\n  ```\n  {}\n  ```",
                r["mode"].as_str().unwrap_or(""),
                r["seed"],
                kinds.join(", "),
                r["reproduce"].as_str().unwrap_or("")
            ));
        }
        for s in skipped {
            rotated.push(format!(
                "`{}` seed {} ({label})",
                s["mode"].as_str().unwrap_or(""),
                s["seed"]
            ));
        }
    }
    if let Some(n) = expect.filter(|n| *n != paths.len()) {
        problems.push(format!(
            "{} reports found, {n} expected: a shard never uploaded.",
            paths.len()
        ));
    }
    let red = !problems.is_empty() || !failing.is_empty();
    let mut md = format!(
        "## {title}: {}\n\n{ran} runs, {passed_runs} passed, {} failed, {} rotated out.\n\n{table}",
        if red { "RED" } else { "green" },
        ran - passed_runs,
        rotated.len()
    );
    if !rotated.is_empty() {
        md.push_str(&format!(
            "\nRotated out (not started before the time limit; they come first on a later night): {}\n",
            rotated.join(", ")
        ));
    }
    timings.sort_by(|a, b| b.0.total_cmp(&a.0));
    if !timings.is_empty() {
        md.push_str("\nSlowest runs (seconds):\n\n| Mode | Seed | Ticks | Seconds | Report |\n| --- | --- | --- | --- | --- |\n");
        for (secs, row) in timings.iter().take(12) {
            // `row` is `| mode | seed | ticks | label |`: put the seconds before the report label.
            let cut = row.rfind(" | ").unwrap_or(row.len());
            md.push_str(&format!("{} | {secs:.0}{}\n", &row[..cut], &row[cut..]));
        }
    }
    let mut issue_text = String::new();
    if red {
        issue_text = format!("The {title} was red.\n\n");
        if !problems.is_empty() {
            issue_text.push_str("Problems:\n");
            for p in &problems {
                issue_text.push_str(&format!("- {p}\n"));
            }
            issue_text.push('\n');
        }
        if !failing.is_empty() {
            issue_text.push_str("Failing runs, each with the command that reproduces it:\n");
            issue_text.push_str(&failing.join("\n"));
            issue_text.push('\n');
        }
        issue_text.push_str("\nSee docs/ai/STABILITY.md, \"Fixing a failure\". This issue is updated by the nightly job, not repeated.\n");
        md.push_str(&format!("\n{issue_text}"));
    }
    if let Some(f) = summary {
        write_file(Path::new(f), &md)?;
    }
    if let (Some(f), true) = (issue, red) {
        write_file(Path::new(f), &issue_text)?;
    }
    if paths.is_empty() && !red {
        return Err(io_error(format!("no report.json below {dir}")));
    }
    Ok(
        json!({ "ok": true, "command": "stability_join", "red": red, "reports": paths.len(),
               "runs": ran, "failed": ran - passed_runs, "rotated_out": rotated.len(),
               "markdown": md }),
    )
}

/// The joined table.
pub fn join_human(v: &Value) -> String {
    v["markdown"].as_str().unwrap_or("").to_string()
}

/// One line per mode run, then the files written.
pub fn human(v: &Value) -> String {
    let mut lines = Vec::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let status = if r["skipped"].is_string() {
            "SKIP"
        } else if r["passed"] == true {
            "ok"
        } else {
            "FAIL"
        };
        let mut line = format!(
            "{status:4} {} seed {} ({} ticks): tick p99 {} ms",
            r["mode"].as_str().unwrap_or(""),
            r["seed"],
            r["ticks"],
            r["tick"]["p99_ms"]
        );
        if let Some(f) = r.get("frame").filter(|f| f.is_object()) {
            line.push_str(&format!(
                ", frame p99 {} ms, worst {} ms",
                f["p99_ms"], f["max_ms"]
            ));
        }
        if let Some(n) = r["late_pipelines"].as_u64().filter(|n| *n > 0) {
            line.push_str(&format!(", {n} pipelines made after warm-up"));
        }
        if let Some(m) = r.get("memory").filter(|m| m.is_object()) {
            line.push_str(&format!(", memory +{} MiB", m["growth_mib"]));
        }
        if r["frame"].is_object() && r["frame_budget_checked"] == false && v["timing_enforced"] == true {
            line.push_str(" (frame budget not checked: software GPU)");
        }
        if let Some(s) = r["skipped"].as_str() {
            line.push_str(&format!(" [{s}]"));
        }
        lines.push(line);
        for f in r["failures"].as_array().into_iter().flatten() {
            lines.push(format!(
                "     {} at tick {}: {}",
                f["kind"].as_str().unwrap_or(""),
                f["tick"],
                f["message"].as_str().unwrap_or("")
            ));
        }
        if r["passed"] != true {
            lines.push(format!(
                "     reproduce: {}",
                r["reproduce"].as_str().unwrap_or("")
            ));
        }
    }
    for k in v["skipped"].as_array().into_iter().flatten() {
        lines.push(format!(
            "SKIP {} seed {} [not started: time limit]",
            k["mode"].as_str().unwrap_or(""),
            k["seed"]
        ));
    }
    lines.push(format!(
        "{} ({} build, timing {}); reports in {}",
        if v["passed"] == true { "PASSED" } else { "FAILED" },
        v["build"].as_str().unwrap_or(""),
        if v["timing_enforced"] == true {
            "checked"
        } else {
            "not checked"
        },
        v["report_dir"].as_str().unwrap_or("")
    ));
    lines.join("\n")
}
