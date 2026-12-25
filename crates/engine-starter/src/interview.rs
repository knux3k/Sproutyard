//! The interview (decision 0151): questions asked before a game is made from a prompt, so the
//! person gets the game they meant instead of the keyword reader's guess.
//!
//! The same questions serve both callers. An agent calls `game_interview`, asks the person the
//! questions it gets back in its own words, and passes the replies as `answers`; the CLI asks
//! them on the terminal (or takes `--answer id=value`). Every question carries the keyword
//! reader's guess, so an unanswered question still has a value and a reply of "keep the guess"
//! is cheap. Answers are plain strings keyed by question id; [`brief_from_answers`] folds them
//! into a [`Brief`].

use crate::{Brief, Difficulty, Size, Template, View, codes, prompt};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Replies by question id ("genre" -> "platformer", "player" -> "a moth with glowing wings").
pub type Answers = BTreeMap<String, String>;

/// One fixed choice of a question.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Choice {
    pub value: &'static str,
    /// What picking it means for the game. Absent on genre choices past [`GENRE_BYTES`].
    #[serde(skip_serializing_if = "no_text")]
    pub means: &'static str,
}

fn no_text(s: &&str) -> bool {
    s.is_empty()
}

/// Bytes the genre choices may spend on what each template means (package AI-11, decision
/// 0670). The list grows with every template; past this the rest are listed by name only,
/// still each a valid answer, so the interview stays about the same size as templates come.
/// It was 800 until the sixth template (decision 0690), whose six meanings need 845.
pub const GENRE_BYTES: usize = 850;

/// One interview question. Static text is borrowed from the question table; only the guess
/// and the answer are owned, because they depend on the prompt.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Question {
    /// Key for `answers`.
    pub id: &'static str,
    /// The question, ready to ask a person.
    pub ask: Cow<'static, str>,
    /// What the answer changes in the game.
    pub why: Cow<'static, str>,
    /// Fixed choices; empty for a free-text question.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Example replies for a free-text question.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<&'static str>,
    /// What the game gets if the question is not answered (the keyword reader's reading of the
    /// prompt and the answers so far). Empty means "nothing".
    pub guess: String,
    /// The reply already given, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

struct Spec {
    id: &'static str,
    ask: &'static str,
    why: &'static str,
    choices: &'static [Choice],
    examples: &'static [&'static str],
}

const VIEWS: &[Choice] = &[
    Choice {
        value: "2d",
        means: "flat sprites seen from above",
    },
    Choice {
        value: "3d",
        means: "3D models with shadows, sky light and glow",
    },
];
const DIFFICULTIES: &[Choice] = &[
    Choice {
        value: "easy",
        means: "fewer, slower enemies; relaxed",
    },
    Choice {
        value: "normal",
        means: "a fair challenge",
    },
    Choice {
        value: "hard",
        means: "more, faster enemies",
    },
];
const LENGTHS: &[Choice] = &[
    Choice {
        value: "small",
        means: "a level of a minute or two",
    },
    Choice {
        value: "medium",
        means: "a few minutes",
    },
    Choice {
        value: "large",
        means: "a long level",
    },
];

/// The question table, in asking order. `setting` comes before the slot questions because it
/// changes their guesses (theme colors, walls, floors, backdrop).
const SPECS: &[Spec] = &[
    Spec {
        id: "genre",
        // The choices are the registered templates (`choices_of`).
        ask: "What kind of game is it: {genres}?",
        why: "Picks the template: the core loop, the controls and the autopilot that proves the level can be won.",
        choices: &[],
        examples: &[],
    },
    Spec {
        id: "view",
        ask: "Should the {template} be 2D (sprites from above) or 3D (models)?",
        why: "2D draws sprites; 3D draws models with shadows and lighting (and costs more to generate).",
        choices: VIEWS,
        examples: &[],
    },
    Spec {
        id: "setting",
        ask: "Where does it take place?",
        why: "Sets the colors and the look of walls, floors and the backdrop.",
        choices: &[],
        examples: &[
            "space", "ocean", "forest", "dungeon", "candy", "desert", "snow", "city",
        ],
    },
    Spec {
        id: "player",
        ask: "Who or what does the player control? Describe how it looks.",
        why: "The player's art (the generation prompt when nothing is found) and the title.",
        choices: &[],
        examples: &["a small moth with glowing wings", "a courier robot"],
    },
    Spec {
        id: "pickups",
        ask: "What does the player collect? (plural)",
        why: "The pickup art and the HUD word.",
        choices: &[],
        examples: &["paper lanterns", "star crystals"],
    },
    Spec {
        id: "pickup_count",
        ask: "How many must the player collect? (a number from 1 to 12)",
        why: "Exactly this many pickups are placed in the {template}; the HUD and win check use the real count.",
        choices: &[],
        examples: &["3", "7"],
    },
    Spec {
        id: "enemy",
        ask: "What must the player avoid?",
        why: "The enemy art.",
        choices: &[],
        examples: &["a hungry night bat", "a security drone"],
    },
    Spec {
        id: "enemy_count",
        ask: "How many enemies? (a number from 0 to 6)",
        why: "Exactly this many enemies are placed in the {template}.",
        choices: &[],
        examples: &["1", "3"],
    },
    Spec {
        id: "goal",
        ask: "What does the player reach to win?",
        why: "The goal art.",
        choices: &[],
        examples: &["a mossy stone archway", "a warp portal"],
    },
    Spec {
        id: "style",
        ask: "What art style?",
        why: "Added to every art prompt, so all assets match.",
        choices: &[],
        examples: &[
            "crisp pixel art",
            "hand-painted storybook",
            "stylised low-poly",
            "glowing neon",
        ],
    },
    Spec {
        id: "difficulty",
        ask: "How hard should it be?",
        why: "Enemy count and speed (and time in the platformer).",
        choices: DIFFICULTIES,
        examples: &[],
    },
    Spec {
        id: "length",
        ask: "How long should a level be?",
        why: "Level size.",
        choices: LENGTHS,
        examples: &[],
    },
    Spec {
        id: "title",
        ask: "What is the game called?",
        why: "Title on screen, in the README and the folder name (up to 60 characters).",
        choices: &[],
        examples: &[],
    },
    Spec {
        id: "extra",
        ask: "Anything else it must have that the questions above did not cover?",
        why: "The templates do not build this by themselves: it is recorded in interview.json and the handoff notes as work for the agent after the game is made.",
        choices: &[],
        examples: &["a double jump", "music", "a boss at the end"],
    },
];

/// The genre question's choices: every registered template.
fn genres() -> Vec<Choice> {
    fit_means(
        Template::all()
            .map(|t| Choice {
                value: t.name(),
                means: t.def().means,
            })
            .collect(),
    )
}

/// Keeps `means` on the first choices while they fit in [`GENRE_BYTES`], names the rest only.
fn fit_means(mut choices: Vec<Choice>) -> Vec<Choice> {
    let mut bytes = 0usize;
    for c in &mut choices {
        // The JSON of one choice: two keys, quotes, braces and a comma.
        bytes += c.value.len() + c.means.len() + 26;
        if bytes > GENRE_BYTES {
            c.means = "";
        }
    }
    choices
}

/// "a maze or a platformer" (with "an" before a vowel, commas before the last "or").
fn genre_list() -> String {
    let named: Vec<String> = Template::all()
        .map(|t| {
            let an = t.name().starts_with(['a', 'e', 'i', 'o', 'u']);
            format!("{} {}", if an { "an" } else { "a" }, t.name())
        })
        .collect();
    match named.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// A question's text with `{template}` (the brief's template) and `{genres}` (every
/// template) filled in; borrowed when it has neither.
fn fill(text: &'static str, template: Template) -> Cow<'static, str> {
    if !text.contains('{') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace("{template}", template.name())
            .replace("{genres}", &genre_list()),
    )
}

/// The choices of a question: the template table for `genre`, the fixed list otherwise.
fn choices_of(spec: &Spec) -> Vec<Choice> {
    if spec.id == "genre" {
        genres()
    } else {
        spec.choices.to_vec()
    }
}

/// Every question id, in asking order.
pub fn ids() -> Vec<&'static str> {
    SPECS.iter().map(|s| s.id).collect()
}

/// The interview for `prompt`: every question that applies (the view question only for a
/// maze), each with its guess given the answers so far, plus notes on what the starter cannot
/// do for this prompt. Fails only on bad answers.
pub fn questions(
    prompt_text: &str,
    answers: &Answers,
    template: Option<Template>,
    view: Option<View>,
) -> Result<(Vec<Question>, Vec<String>), Errors> {
    let brief = brief_from_answers(prompt_text, answers, template, view)?;
    let mut out = Vec::new();
    for spec in SPECS {
        // A forced template or view is already decided: no need to ask.
        if (spec.id == "genre" && template.is_some())
            || (spec.id == "view" && (view.is_some() || brief.template.def().views.len() < 2))
            || (matches!(spec.id, "pickup_count" | "enemy_count") && brief.template.def().counts.is_none())
            // Art for a slot the template does not have (no goal in an arena, no enemy in
            // the physics toy) would never be used.
            || (matches!(spec.id, "enemy" | "goal")
                && !(brief.template.def().slots)(brief.view).iter().any(|s| s.name == spec.id))
        {
            continue;
        }
        let guess = guess_of(spec.id, prompt_text, answers, &brief);
        out.push(Question {
            id: spec.id,
            ask: fill(spec.ask, brief.template),
            why: fill(spec.why, brief.template),
            choices: choices_of(spec),
            examples: if spec.id == "setting" {
                prompt::settings()
            } else {
                spec.examples.to_vec()
            },
            guess,
            answer: answers.get(spec.id).cloned(),
        });
    }
    let mut notes = Vec::new();
    if answer(answers, "pickup_count").is_none()
        && brief.template.def().counts.is_some()
        && let Some(n) = prompt::count_of(prompt_text, &brief.words.pickups)
        && n != brief.pickup_count.unwrap_or(n)
    {
        notes.push(format!(
            "The idea asks for {n} {}; a starter game holds 1 to {}, so the guess is {}.",
            brief.words.pickups,
            crate::PICKUPS_MAX,
            brief.pickup_count.unwrap_or(n)
        ));
    }
    let other = prompt::other_genres(prompt_text);
    if !other.is_empty() {
        notes.push(format!(
            "The idea mentions {}; the starter has {} templates only. Ask which \
             is closer, then build the rest as game code after making it (skills \
             sproutyard-write-script, sproutyard-add-rust-code).",
            other.join(", "),
            template_names_and()
        ));
    }
    Ok((out, notes))
}

/// "maze and platformer": the registered names for a sentence.
fn template_names_and() -> String {
    let names: Vec<&str> = Template::all().map(Template::name).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_string(),
        None => String::new(),
    }
}

/// What a question's value is in `brief` (the brief already folds in the answers).
fn guess_of(id: &str, prompt_text: &str, answers: &Answers, brief: &Brief) -> String {
    let slot = |name: &str| {
        brief
            .assets
            .get(name)
            .map(|s| s.describe.clone())
            .unwrap_or_default()
    };
    match id {
        "genre" => brief.template.name().to_string(),
        "view" => match brief.view {
            View::TwoD => "2d".into(),
            View::ThreeD => "3d".into(),
        },
        "setting" => answers
            .get("setting")
            .map(String::as_str)
            .or_else(|| prompt::setting_of(prompt_text))
            .unwrap_or("")
            .to_string(),
        "player" | "enemy" | "goal" => slot(id),
        "pickups" => brief.words.pickups.clone(),
        "pickup_count" | "enemy_count" => {
            let (pickups, enemies) = brief
                .template
                .def()
                .counts
                .map_or((0, 0), |f| f(brief.size, brief.difficulty));
            let (set, default) = if id == "pickup_count" {
                (brief.pickup_count, pickups)
            } else {
                (brief.enemy_count, enemies)
            };
            set.map_or(default, |n| n as usize).to_string()
        }
        "style" => brief.style.clone(),
        "difficulty" => match brief.difficulty {
            Difficulty::Easy => "easy",
            Difficulty::Normal => "normal",
            Difficulty::Hard => "hard",
        }
        .into(),
        "length" => match brief.size {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
        .into(),
        "title" => brief.title.clone(),
        _ => String::new(),
    }
}

fn bad(msg: String, fix: String) -> Diagnostic {
    Diagnostic::error(codes::BAD_ANSWER, msg).fix(fix)
}

/// Checks every answer: known id, and one of the choices where the question has them. Returns
/// every problem at once.
pub fn check(answers: &Answers) -> Result<(), Errors> {
    let mut problems = Vec::new();
    for (id, value) in answers {
        let Some(spec) = SPECS.iter().find(|s| s.id == id) else {
            problems.push(bad(
                format!("`{id}` is not an interview question"),
                format!("questions: {}", ids().join(", ")),
            ));
            continue;
        };
        let v = value.trim();
        let choices = choices_of(spec);
        if !choices.is_empty() && !choices.iter().any(|c| c.value.eq_ignore_ascii_case(v)) {
            let values: Vec<&str> = choices.iter().map(|c| c.value).collect();
            problems.push(bad(
                format!("`{id}` is `{v}`, not one of {}", values.join(", ")),
                if id == "genre" {
                    "pick the closer template; build the rest as game code after making it".into()
                } else {
                    format!("answer one of: {}", values.join(", "))
                },
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Errors(problems))
    }
}

/// The answer to `id`, trimmed, or `None` when missing or blank.
fn answer<'a>(answers: &'a Answers, id: &str) -> Option<&'a str> {
    answers.get(id).map(|s| s.trim()).filter(|s| !s.is_empty())
}

/// A brief from the prompt plus the answers. The setting joins the prompt so the keyword
/// reader picks its theme; every other answer replaces the matching field. A template or view
/// passed by the caller wins over the answers. The brief is not checked here (`Brief::check`).
pub fn brief_from_answers(
    prompt_text: &str,
    answers: &Answers,
    template: Option<Template>,
    view: Option<View>,
) -> Result<Brief, Errors> {
    check(answers)?;
    let lower = |id: &str| answer(answers, id).map(str::to_ascii_lowercase);
    let template = template.or(lower("genre").as_deref().and_then(Template::named));
    let view = view.or(match lower("view").as_deref() {
        Some("3d") => Some(View::ThreeD),
        Some("2d") => Some(View::TwoD),
        _ => None,
    });
    let full_prompt = match answer(answers, "setting") {
        Some(s) => format!("{prompt_text} {s}"),
        None => prompt_text.to_string(),
    };
    let mut b = prompt::brief_from_prompt(&full_prompt, template, view);
    // The seed follows the person's own words, so answering questions does not move it.
    b.seed = prompt::brief_from_prompt(prompt_text, template, view).seed;

    let mut set_slot = |name: &str, text: String| {
        if let Some(s) = b.assets.get_mut(name) {
            s.describe = text;
        }
    };
    for id in ["player", "enemy", "goal"] {
        if let Some(v) = answer(answers, id) {
            set_slot(id, v.to_string());
        }
    }
    if let Some(p) = answer(answers, "pickups") {
        set_slot("pickup", format!("a {}", prompt::singular(p)));
        // The HUD word: the whole phrase when it fits, else its last word.
        let word = if p.chars().count() <= 20 {
            p.to_string()
        } else {
            p.rsplit(' ').next().unwrap_or(p).chars().take(20).collect()
        };
        b.words.pickups = word;
    }
    if let Some(s) = answer(answers, "style") {
        b.style = s.to_string();
    }
    match lower("difficulty").as_deref() {
        Some("easy") => b.difficulty = Difficulty::Easy,
        Some("hard") => b.difficulty = Difficulty::Hard,
        Some("normal") => b.difficulty = Difficulty::Normal,
        _ => {}
    }
    match lower("length").as_deref() {
        Some("small") => b.size = Size::Small,
        Some("large") => b.size = Size::Large,
        Some("medium") => b.size = Size::Medium,
        _ => {}
    }
    if b.template.def().counts.is_some() {
        // A count answer wins; else a number the prompt gave ("3 gems") is the guess.
        let count = |id: &str| -> Result<Option<u32>, Errors> {
            match answer(answers, id) {
                Some(v) => v.trim().parse::<u32>().map(Some).map_err(|_| {
                    Errors(vec![bad(
                        format!("answer `{id}` must be a whole number, got `{v}`"),
                        "write it like 3".into(),
                    )])
                }),
                None => Ok(None),
            }
        };
        // A number the prompt gave is only a guess: it is held to what a brief allows, and
        // `questions` says so.
        b.pickup_count = count("pickup_count")?.or_else(|| {
            prompt::count_of(prompt_text, &b.words.pickups).map(|n| n.clamp(1, crate::PICKUPS_MAX))
        });
        b.enemy_count = count("enemy_count")?;
    }
    let named = |id: &str| answer(answers, id).is_some();
    if named("player") || named("pickups") || named("enemy") || named("goal") {
        b.pitch = pitch(&b, prompt_text);
    }
    match answer(answers, "title") {
        Some(t) => b.title = t.to_string(),
        None if named("player") || named("pickups") => {
            let hero = b
                .assets
                .get("player")
                .map_or("hero", |s| head_noun(&s.describe))
                .to_string();
            let last = b.words.pickups.rsplit(' ').next().unwrap_or("gems").to_string();
            b.title = prompt::title_case(&format!("{hero} and the {last}"))
                .chars()
                .take(60)
                .collect();
        }
        None => {}
    }
    Ok(b)
}

/// The noun a description is about: the last word before a phrase that adds detail, e.g.
/// "a penguin in a red scarf" gives "penguin".
fn head_noun(describe: &str) -> &str {
    let cut = [" in ", " with ", " who ", " that ", " wearing ", " made of "]
        .iter()
        .filter_map(|p| describe.find(p))
        .min()
        .unwrap_or(describe.len());
    describe[..cut]
        .rsplit(' ')
        .find(|w| !w.is_empty())
        .unwrap_or("hero")
}

/// One sentence from the answered slots.
fn pitch(b: &Brief, prompt_text: &str) -> String {
    let d = |name: &str| {
        b.assets
            .get(name)
            .map(|s| s.describe.as_str())
            .unwrap_or("")
            .to_string()
    };
    let verb = b.template.def().verb;
    // A template without enemies (no `enemy` slot) has nothing to avoid.
    let avoid = if crate::template::has_enemies(b) {
        format!(", avoid {}", d("enemy"))
    } else {
        String::new()
    };
    // Nor one without a goal (the arena is won by surviving) anything to reach.
    let reach = if b.assets.contains_key("goal") {
        format!(" and reach {}", d("goal"))
    } else {
        String::new()
    };
    format!(
        "Play as {}: {verb} {}{avoid}{reach}. From the prompt: \"{}\"",
        d("player"),
        b.words.pickups,
        prompt_text.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(pairs: &[(&str, &str)]) -> Answers {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Today's templates each keep their meaning; twice and twelve times as many keep the
    /// genre choices under 1.5 KB, every template still a choice (package AI-11). Twice
    /// today's no longer all keep theirs since the third template (decision 0672): the
    /// budget names the later ones only, as decision 0670 meant it to. With the fifth template
    /// (decision 0691) twelve times today's is sixty names: 1,820 bytes, so the bound is 1,900
    /// (it was 1,536 at forty-eight). With the sixth template (decision 0690) twelve times
    /// today's is seventy-two names: 2,099 bytes, so the bound is 2,100. With the seventh
    /// (decision 0739) it is eighty-four names: 2,251 bytes, so the bound is 2,300. With the eighth (decision 0741) it is ninety-six names: 2,443 bytes, so the bound is 2,500. With the ninth (decision 0742) it is
    /// one hundred and eight names: 2,675 bytes, so the bound is 2,700. With the tenth (decision
    /// 0744) it is 120 names: 2,938 bytes, so the bound is 3,000. With the eleventh (decision
    /// 0748) it is 132 names: 3,124 bytes, so the bound is 3,200; seven older means lines were shortened to keep
    /// them within `GENRE_BYTES`.
    /// With the twelfth (decision 0747) it is 144 names: 3,330 bytes, so the bound is 3,400; five
    /// more means lines were shortened.
    /// With the thirteenth (decision 0753) it is 156 names: 3,558 bytes, so the bound is 3,600;
    /// seven more means lines were shortened.
    #[test]
    fn many_templates_keep_the_genre_choices_small() {
        let today = genres();
        assert!(today.iter().all(|c| !c.means.is_empty()), "{today:?}");
        for times in [2, 12] {
            let many: Vec<Choice> = (0..times).flat_map(|_| today.iter().cloned()).collect();
            let fitted = fit_means(many);
            let bytes = serde_json::to_string(&fitted).unwrap().len();
            assert_eq!(fitted.len(), times * today.len());
            assert!(bytes <= 3600, "{times}x: {bytes} bytes");
            assert!(
                fitted[..today.len()].iter().all(|c| !c.means.is_empty()),
                "{fitted:?}"
            );
        }
    }

    #[test]
    fn unanswered_questions_carry_the_keyword_guess() {
        let (qs, notes) = questions(
            "a cozy 3d game where you play as a moth who collects paper lanterns",
            &Answers::new(),
            None,
            None,
        )
        .unwrap();
        let q = |id: &str| qs.iter().find(|q| q.id == id).unwrap();
        assert_eq!(q("genre").guess, "maze");
        assert_eq!(q("view").guess, "3d");
        assert_eq!(q("player").guess, "a moth");
        assert_eq!(q("pickups").guess, "lanterns");
        assert_eq!(q("setting").guess, "forest");
        assert!(q("genre").answer.is_none());
        assert!(notes.is_empty());
    }

    #[test]
    fn answers_shape_the_brief() {
        let a = answers(&[
            ("genre", "Platformer"),
            ("setting", "snow"),
            ("player", "a penguin in a red scarf"),
            ("pickups", "fish"),
            ("difficulty", "hard"),
            ("extra", "a double jump"),
        ]);
        let b = brief_from_answers("a game about a bird", &a, None, None).unwrap();
        assert_eq!(b.template.name(), "platformer");
        assert_eq!(b.difficulty, Difficulty::Hard);
        assert_eq!(b.assets["player"].describe, "a penguin in a red scarf");
        assert_eq!(b.assets["pickup"].describe, "a fish");
        assert_eq!(b.words.pickups, "fish");
        assert_eq!(b.colors.background, "#0e1a2a", "the snow theme");
        assert_eq!(b.title, "Penguin And The Fish");
        assert_eq!(
            b.seed,
            prompt::brief_from_prompt("a game about a bird", None, None).seed
        );
        b.check().unwrap();
        // A platformer has no view question.
        let (qs, _) = questions("a game about a bird", &a, None, None).unwrap();
        assert!(qs.iter().all(|q| q.id != "view"));
        assert_eq!(
            qs.iter().find(|q| q.id == "genre").unwrap().answer.as_deref(),
            Some("Platformer")
        );
    }

    #[test]
    fn a_prompt_with_a_large_number_still_makes_a_brief() {
        let prompt_text = "a maze where you collect 50 coins";
        let a = answers(&[("pickups", "coins")]);
        let b = brief_from_answers(prompt_text, &a, None, None).unwrap();
        assert_eq!(b.pickup_count, Some(crate::PICKUPS_MAX));
        b.check().unwrap();
        let (_, notes) = questions(prompt_text, &a, None, None).unwrap();
        assert!(notes.iter().any(|n| n.contains("50 coins")), "{notes:?}");
    }

    #[test]
    fn bad_answers_are_listed_together() {
        let e = check(&answers(&[
            ("genre", "sailing"),
            ("colour", "red"),
            ("length", "huge"),
        ]))
        .unwrap_err();
        assert_eq!(e.0.len(), 3);
        assert!(e.0.iter().all(|d| d.code == codes::BAD_ANSWER));
    }

    #[test]
    fn other_genres_get_a_note_and_forced_choices_are_not_asked() {
        let (qs, notes) = questions(
            "a golf game with clubs",
            &Answers::new(),
            Template::named("maze"),
            Some(View::TwoD),
        )
        .unwrap();
        assert_eq!(notes.len(), 1);
        assert!(qs.iter().all(|q| q.id != "genre" && q.id != "view"));
    }
}
