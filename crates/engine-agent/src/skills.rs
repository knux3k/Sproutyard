//! Agent skills shipped with the engine (decision 0160): one folder per task under
//! `.claude/skills/` with a `SKILL.md` (front matter `name` and `description`, then the
//! procedure). A skill-aware agent always sees the descriptions and loads a body only when
//! the task matches. The files are compiled in, so a game's binary can list them, hand one
//! out over MCP, and install them into the game's own repository.

use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One shipped skill.
pub struct Skill {
    /// Folder name and front matter `name`.
    pub name: &'static str,
    /// The whole `SKILL.md`.
    pub text: &'static str,
    /// Cargo feature the skill's operations need; skills of parts left out of a build are
    /// not listed or installed.
    pub feature: Option<&'static str>,
    /// Pages beside `SKILL.md` (decision 0667): longer material one line of `SKILL.md`
    /// points at, read with `skills_get` and `page`, so a skill can grow without a new
    /// description in every agent's context.
    pub pages: &'static [Page],
}

/// One page of a skill: a Markdown file beside its `SKILL.md`.
pub struct Page {
    /// File name, such as `steam.md`.
    pub name: &'static str,
    pub text: &'static str,
}

macro_rules! skill {
    ($name:literal) => {
        skill!($name, None, [])
    };
    ($name:literal, $feature:expr) => {
        skill!($name, $feature, [])
    };
    ($name:literal, $feature:expr, [$($page:literal),*]) => {
        Skill {
            name: $name,
            text: include_str!(concat!("../../../.claude/skills/", $name, "/SKILL.md")),
            feature: $feature,
            pages: &[$(Page {
                name: $page,
                text: include_str!(concat!("../../../.claude/skills/", $name, "/", $page)),
            }),*],
        }
    };
}

/// Every skill in the repository, sorted by name. `sproutyard-*` skills are for games and
/// are installed into game projects; `engine-*` skills are for work on the engine itself.
pub const ALL: &[Skill] = &[
    skill!("engine-add-operation"),
    skill!("engine-add-scene-or-mode"),
    skill!("engine-add-skill"),
    skill!("engine-finish-change"),
    skill!("engine-rename-brand"),
    skill!("sproutyard-add-rust-code", None, ["meshes-shaders.md"]),
    skill!(
        "sproutyard-animate-model",
        None,
        [
            "crowd.md",
            "events.md",
            "hands-react.md",
            "ik.md",
            "ragdoll.md",
            "retarget.md",
            "timeline.md"
        ]
    ),
    skill!(
        "sproutyard-build-scene",
        None,
        [
            "controls.md",
            "levels.md",
            "prefabs.md",
            "sprites.md",
            "fonts.md",
            "settings.md",
            "languages.md",
            "access.md",
            "tilemaps.md",
            "grid-maps.md",
            "terrain.md",
            "terrain-tiles.md",
            "world-recipes.md",
            "ground-stores.md",
            "scatter.md",
            "paths.md",
            "lines.md",
            "fluids.md",
            "weather.md",
            "world-cells.md",
            "cameras.md",
            "physics-shapes.md",
            "vehicles.md",
            "structures.md"
        ]
    ),
    skill!("sproutyard-find-assets", Some("pool"), ["bench.md", "recolor.md"]),
    skill!("sproutyard-find-slowdown", None, ["physics.md", "profiles.md"]),
    skill!("sproutyard-generate-assets", Some("generate")),
    skill!("sproutyard-handoff", None, ["merging.md"]),
    skill!("sproutyard-inspect-scene", Some("editor")),
    skill!(
        "sproutyard-light-scene",
        None,
        [
            "baked-light.md",
            "decals.md",
            "glass.md",
            "lights-2d.md",
            "particles.md",
            "post-effects.md",
            "sky.md"
        ]
    ),
    skill!("sproutyard-make-game", Some("starter"), ["kits.md"]),
    skill!(
        "sproutyard-make-vr",
        None,
        ["gaze.md", "gestures.md", "hands.md", "head-sound.md"]
    ),
    skill!(
        "sproutyard-multiplayer",
        Some("netplay"),
        [
            "desync.md",
            "join-code.md",
            "migration.md",
            "platform.md",
            "rollback.md",
            "serve.md",
            "sessions.md"
        ]
    ),
    skill!("sproutyard-package-game", Some("package"), ["android.md"]),
    skill!("sproutyard-port-unity-unreal", Some("port")),
    skill!(
        "sproutyard-round-worlds",
        Some("nav"),
        ["crowds.md", "ground.md", "links.md"]
    ),
    skill!("sproutyard-save-games", Some("save")),
    skill!(
        "sproutyard-synth-audio",
        None,
        ["many-sounds.md", "music-flow.md", "sound-effects.md", "space.md"]
    ),
    skill!("sproutyard-test-game", None, ["playtests.md"]),
    skill!("sproutyard-tune-render-cost", None, ["edges.md"]),
    skill!(
        "sproutyard-world-ui",
        Some("ui3d"),
        ["focus.md", "hud.md", "layout.md", "motion.md", "text.md"]
    ),
    skill!("sproutyard-write-job", Some("jobs-ts")),
    skill!(
        "sproutyard-write-script",
        Some("script"),
        [
            "ask.md",
            "game-data.md",
            "noise.md",
            "shared-code.md",
            "slow-systems.md",
            "time.md",
            "touch.md",
            "tweens.md"
        ]
    ),
];

/// Folders a skill-aware agent reads project skills from: `.claude/skills` (Claude Code and
/// agents that follow it) and `.agents/skills` (the shared folder of the open format).
pub const TARGETS: &[(&str, &str)] = &[("claude", ".claude/skills"), ("agents", ".agents/skills")];

impl Skill {
    /// `game` for skills installed into game projects, `engine` for engine work.
    pub fn audience(&self) -> &'static str {
        if self.name.starts_with("engine-") {
            "engine"
        } else {
            "game"
        }
    }

    /// The front matter `description` (one line).
    pub fn description(&self) -> &'static str {
        front_matter(self.text, "description").unwrap_or("")
    }

    pub fn compiled_in(&self) -> bool {
        self.feature.is_none_or(|f| crate::FEATURES.contains(&f))
    }
}

/// A one-line front matter value of a `SKILL.md`.
pub fn front_matter<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            break;
        }
        if let Some(value) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            return Some(value.trim());
        }
    }
    None
}

/// Game skills of this build, in name order.
fn game_skills() -> impl Iterator<Item = &'static Skill> {
    ALL.iter().filter(|s| s.audience() == "game" && s.compiled_in())
}

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "skills_list",
            "List the task skills: name and when to use each, a page at a time (`next_offset`); \
             `query` filters by word. Read the matching one with skills_get before a task.",
            false,
            list,
        ),
        op(
            "skills_get",
            "One skill's instructions: the tested procedure, traps and checks for a kind of task. \
             With `page`, one of the longer pages the skill's instructions name.",
            false,
            get,
        ),
        op(
            "skills_install",
            "Write or refresh the game skills in a project (`.claude/skills`, `.agents/skills`) so \
             skill-aware agents load them by themselves. The project's own skills are left alone.",
            true,
            install,
        ),
    ]
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// Also list the skills for work on the engine itself (default: game skills only).
    #[serde(default)]
    pub engine: bool,
    /// Only skills whose name or description has this word (case ignored).
    pub query: Option<String>,
    /// First skill of the page (default 0).
    #[serde(default)]
    pub offset: usize,
    /// Skills per page. Default: what fits in about 1.4 KB.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct SkillSummary {
    pub name: String,
    /// What the skill does and when to use it.
    pub description: String,
    /// `game` or `engine`.
    pub audience: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ListOutput {
    pub skills: Vec<SkillSummary>,
    /// All skills that match, so a cut page is visible.
    pub total: usize,
    /// Offset of the next page; absent on the last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

fn list(_: &mut Agent, input: ListInput) -> Result<ListOutput, Errors> {
    let query = input.query.as_deref().map(str::to_lowercase);
    let all: Vec<SkillSummary> = ALL
        .iter()
        .filter(|s| s.compiled_in() && (input.engine || s.audience() == "game"))
        .filter(|s| {
            query.as_ref().is_none_or(|q| {
                s.name.to_lowercase().contains(q) || s.description().to_lowercase().contains(q)
            })
        })
        .map(|s| SkillSummary {
            name: s.name.into(),
            description: s.description().into(),
            audience: s.audience().into(),
        })
        .collect();
    let (skills, next_offset) = crate::page(&all, input.offset, input.limit);
    Ok(ListOutput {
        skills,
        total: all.len(),
        next_offset,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetInput {
    /// Skill name from skills_list.
    pub name: String,
    /// A page the skill's instructions name (such as `steam.md`). Default: the instructions.
    pub page: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct GetOutput {
    pub name: String,
    /// The instructions (or the page), without the front matter.
    pub instructions: String,
    /// Pages this skill has, readable with `page`.
    pub pages: Vec<String>,
}

fn get(_: &mut Agent, input: GetInput) -> Result<GetOutput, Errors> {
    let Some(skill) = ALL.iter().find(|s| s.name == input.name) else {
        return Err(
            Diagnostic::error(codes::NOT_FOUND, format!("no skill named `{}`", input.name))
                .fix("list the names with skills_list (`engine: true` for engine skills)")
                .into(),
        );
    };
    let pages = skill.pages.iter().map(|p| p.name.to_string()).collect();
    let instructions = match &input.page {
        None => body(skill.text),
        Some(page) => match skill.pages.iter().find(|p| p.name == *page) {
            Some(p) => p.text,
            None => {
                return Err(Diagnostic::error(
                    codes::NOT_FOUND,
                    format!("skill `{}` has no page `{page}`", skill.name),
                )
                .fix("the pages are listed in `pages` of the skill's own instructions")
                .into());
            }
        },
    };
    Ok(GetOutput {
        name: skill.name.into(),
        instructions: instructions.into(),
        pages,
    })
}

/// A `SKILL.md` without its front matter.
pub fn body(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].trim_start_matches(['\r', '\n']),
        None => text,
    }
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct InstallInput {
    /// Project folder to install into (default: the project root).
    pub path: Option<String>,
    /// Which skill folders to write: `claude` (`.claude/skills`) and `agents`
    /// (`.agents/skills`). Default: both.
    pub targets: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
pub struct InstallOutput {
    /// Skill names installed.
    pub skills: Vec<String>,
    /// Skill folders written, relative to the project root.
    pub folders: Vec<String>,
    /// Files written.
    pub files: usize,
}

fn install(agent: &mut Agent, input: InstallInput) -> Result<InstallOutput, Errors> {
    let base = input.path.unwrap_or_default();
    let base = base.trim_end_matches(['/', '\\']);
    let names = input
        .targets
        .unwrap_or_else(|| TARGETS.iter().map(|(n, _)| n.to_string()).collect());
    let mut folders = Vec::new();
    for name in &names {
        let Some((_, folder)) = TARGETS.iter().find(|(n, _)| n == name) else {
            return Err(
                Diagnostic::error(codes::BAD_INPUT, format!("unknown target `{name}`"))
                    .fix("use `claude`, `agents` or both")
                    .into(),
            );
        };
        folders.push(if base.is_empty() || base == "." {
            folder.to_string()
        } else {
            format!("{base}/{folder}")
        });
    }
    let files = install_into(agent, &folders)?;
    Ok(InstallOutput {
        skills: game_skills().map(|s| s.name.to_string()).collect(),
        folders,
        files,
    })
}

/// Writes every game skill of this build under each folder. Returns the file count.
pub(crate) fn install_into(agent: &Agent, folders: &[String]) -> Result<usize, Errors> {
    let mut files = 0;
    for folder in folders {
        for skill in game_skills() {
            agent.write_file(
                &format!("{folder}/{}/SKILL.md", skill.name),
                skill.text.as_bytes(),
            )?;
            files += 1;
            for page in skill.pages {
                agent.write_file(
                    &format!("{folder}/{}/{}", skill.name, page.name),
                    page.text.as_bytes(),
                )?;
                files += 1;
            }
        }
    }
    Ok(files)
}
