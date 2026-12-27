//! Controllers and hands: one OpenXR action set with the engine's fixed controller inputs
//! (`xr:<hand>/<input>`, `engine_input::XR_INPUTS`), suggested bindings for the common
//! controller families, tracked poses, hand tracking and haptics.
//!
//! Games never see OpenXR paths: they bind their actions to `xr:` inputs in the action map,
//! and the runtime (SteamVR and others let players rebind) maps controllers onto these.

use crate::{XrError, codes};
use engine_input::InputEvent;
use engine_xr::gaze::{Gaze, GazeStatus};
use engine_xr::pose::{self, Pose, XrSource};
use engine_xr::{Hand, HapticPulse, controller};
use openxr as xr;
use std::collections::BTreeMap;

const HANDS: [&str; 2] = ["left", "right"];

pub struct Controls {
    set: xr::ActionSet,
    hand_paths: [xr::Path; 2],
    trigger: xr::Action<f32>,
    squeeze: xr::Action<f32>,
    stick: xr::Action<xr::Vector2f>,
    stick_click: xr::Action<bool>,
    primary: xr::Action<bool>,
    secondary: xr::Action<bool>,
    menu: xr::Action<bool>,
    // Only the Steam Frame has these (decision 0914); other controllers leave them 0.
    bumper: xr::Action<bool>,
    button_x: xr::Action<bool>,
    button_y: xr::Action<bool>,
    dpad_left: xr::Action<bool>,
    dpad_right: xr::Action<bool>,
    grip: xr::Action<xr::Posef>,
    aim: xr::Action<xr::Posef>,
    haptic: xr::Action<xr::Haptic>,
    /// Only when the game asked and the runtime offers it (decision 0990).
    gaze: Option<GazeAction>,
    /// Controller families whose suggested bindings the runtime refused (reported).
    pub refused_profiles: Vec<String>,
    /// The family number of the controller in each hand (`engine_xr::controller`), set from
    /// the runtime's current interaction profile when it reports a change.
    pub families: [u8; 2],
}

/// The eye gaze action (`XR_EXT_eye_gaze_interaction`), in an action set of its own: a runtime
/// may ask the player to calibrate at the first sync that has it, so it is synced only while
/// the player has gaze on.
struct GazeAction {
    set: xr::ActionSet,
    pose: xr::Action<xr::Posef>,
}

/// Per-session objects made after the session exists.
pub struct Spaces {
    grip: [xr::Space; 2],
    aim: [xr::Space; 2],
    view: xr::Space,
    gaze: Option<xr::Space>,
    hands: Option<[xr::HandTracker; 2]>,
}

/// One hand's joints this frame (play space), for drawing hands. 26 joints in OpenXR order
/// (`XR_EXT_hand_tracking`): palm, wrist, then thumb to little finger, base to tip.
#[derive(Debug, Clone)]
pub struct HandJoints {
    pub positions: Vec<[f32; 3]>,
    pub radii: Vec<f32>,
}

/// What [`Controls::read`] found this frame.
#[derive(Default)]
pub struct Reading {
    pub events: Vec<InputEvent>,
    pub joints: [Option<HandJoints>; 2],
    /// How many of head, left grip and right grip are tracked.
    pub tracked_sources: usize,
}

fn path(i: &xr::Instance, s: &str) -> Result<xr::Path, XrError> {
    i.string_to_path(s)
        .map_err(|e| XrError::new(codes::SESSION, format!("bad OpenXR path {s}: {e}")))
}

fn act_err(e: xr::sys::Result) -> XrError {
    XrError::new(codes::SESSION, format!("cannot create input actions: {e}"))
}

/// Suggested bindings: (profile, [(action, path suffix after /user/hand/<hand>/)]).
/// `*` binds both hands; `L:`/`R:` one hand.
const PROFILES: &[(&str, &[(&str, &str)])] = &[
    (
        "/interaction_profiles/khr/simple_controller",
        &[
            ("trigger", "*input/select/click"),
            ("menu", "*input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "/interaction_profiles/oculus/touch_controller",
        &[
            ("trigger", "*input/trigger/value"),
            ("squeeze", "*input/squeeze/value"),
            ("stick", "*input/thumbstick"),
            ("stick_click", "*input/thumbstick/click"),
            ("primary", "L:input/x/click"),
            ("secondary", "L:input/y/click"),
            ("primary", "R:input/a/click"),
            ("secondary", "R:input/b/click"),
            ("menu", "L:input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "/interaction_profiles/valve/index_controller",
        &[
            ("trigger", "*input/trigger/value"),
            // How hard the grip is pressed, not `squeeze/value`, which follows how far the
            // sensed fingers curl (decision 0912).
            ("squeeze", "*input/squeeze/force"),
            ("stick", "*input/thumbstick"),
            ("stick_click", "*input/thumbstick/click"),
            ("primary", "*input/a/click"),
            ("secondary", "*input/b/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "/interaction_profiles/htc/vive_controller",
        &[
            ("trigger", "*input/trigger/value"),
            ("squeeze", "*input/squeeze/click"),
            ("stick", "*input/trackpad"),
            // No face buttons: the trackpad press is primary (decision 0912).
            ("primary", "*input/trackpad/click"),
            ("menu", "*input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "/interaction_profiles/microsoft/motion_controller",
        &[
            ("trigger", "*input/trigger/value"),
            ("squeeze", "*input/squeeze/click"),
            ("stick", "*input/thumbstick"),
            ("stick_click", "*input/thumbstick/click"),
            // No face buttons: the trackpad press is primary (decision 0912).
            ("primary", "*input/trackpad/click"),
            ("menu", "*input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
];

/// The Steam Frame controller (decision 0727). Its profile exists only when the runtime offers
/// [`FRAME_EXTENSION`], so it is suggested only then. Left has no face buttons, so primary and
/// secondary are the d-pad's down and up (as SteamVR remaps Touch), menu is View; right has
/// A, B and Menu.
pub const FRAME_EXTENSION: &str = "XR_VALVE_frame_controller_interaction";
const FRAME_PROFILE: (&str, &[(&str, &str)]) = (
    "/interaction_profiles/valve/frame_controller_valve",
    &[
        ("trigger", "*input/trigger/value"),
        ("squeeze", "*input/squeeze/value"),
        ("stick", "*input/thumbstick"),
        ("stick_click", "*input/thumbstick/click"),
        ("primary", "L:input/dpad_down/click"),
        ("secondary", "L:input/dpad_up/click"),
        ("primary", "R:input/a/click"),
        ("secondary", "R:input/b/click"),
        ("menu", "L:input/view/click"),
        ("menu", "R:input/menu/click"),
        // Decision 0914: the bumpers, the right hand's X and Y, the d-pad's sides.
        ("bumper", "*input/bumper/click"),
        ("button_x", "R:input/x/click"),
        ("button_y", "R:input/y/click"),
        ("dpad_left", "L:input/dpad_left/click"),
        ("dpad_right", "L:input/dpad_right/click"),
        ("grip", "*input/grip/pose"),
        ("aim", "*input/aim/pose"),
        ("haptic", "*output/haptic"),
    ],
);

/// Controller families whose profile exists only with an extension (decision 0913):
/// (extension, profile, bindings). Each is suggested only when the runtime offers its
/// extension and the instance enables it, so a runtime without it never sees the path. Paths
/// are from the OpenXR registry. All have Touch's layout: X and Y on the left, A and B on the
/// right.
pub const EXTENSION_PROFILES: [(&str, &str, Bindings); 6] = [
    (
        "XR_EXT_hp_mixed_reality_controller",
        "/interaction_profiles/hp/mixed_reality_controller",
        &[
            ("trigger", "*input/trigger/value"),
            ("squeeze", "*input/squeeze/value"),
            ("stick", "*input/thumbstick"),
            ("stick_click", "*input/thumbstick/click"),
            ("primary", "L:input/x/click"),
            ("secondary", "L:input/y/click"),
            ("primary", "R:input/a/click"),
            ("secondary", "R:input/b/click"),
            ("menu", "*input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "XR_HTC_vive_cosmos_controller_interaction",
        "/interaction_profiles/htc/vive_cosmos_controller",
        &[
            ("trigger", "*input/trigger/value"),
            // The Cosmos grip is a button only.
            ("squeeze", "*input/squeeze/click"),
            ("stick", "*input/thumbstick"),
            ("stick_click", "*input/thumbstick/click"),
            ("primary", "L:input/x/click"),
            ("secondary", "L:input/y/click"),
            ("primary", "R:input/a/click"),
            ("secondary", "R:input/b/click"),
            ("menu", "L:input/menu/click"),
            ("grip", "*input/grip/pose"),
            ("aim", "*input/aim/pose"),
            ("haptic", "*output/haptic"),
        ],
    ),
    (
        "XR_HTC_vive_focus3_controller_interaction",
        "/interaction_profiles/htc/vive_focus3_controller",
        TOUCH_LAYOUT,
    ),
    (
        "XR_BD_controller_interaction",
        "/interaction_profiles/bytedance/pico4_controller",
        TOUCH_LAYOUT,
    ),
    (
        "XR_META_touch_controller_plus",
        "/interaction_profiles/meta/touch_controller_plus",
        TOUCH_LAYOUT,
    ),
    (
        "XR_FB_touch_controller_pro",
        "/interaction_profiles/facebook/touch_controller_pro",
        TOUCH_LAYOUT,
    ),
];

/// (action, path suffix) pairs, as in [`PROFILES`].
type Bindings = &'static [(&'static str, &'static str)];

/// Touch's layout, shared by the families that copy it: an analog grip, X and Y on the left,
/// A and B on the right, Menu on the left.
const TOUCH_LAYOUT: Bindings = &[
    ("trigger", "*input/trigger/value"),
    ("squeeze", "*input/squeeze/value"),
    ("stick", "*input/thumbstick"),
    ("stick_click", "*input/thumbstick/click"),
    ("primary", "L:input/x/click"),
    ("secondary", "L:input/y/click"),
    ("primary", "R:input/a/click"),
    ("secondary", "R:input/b/click"),
    ("menu", "L:input/menu/click"),
    ("grip", "*input/grip/pose"),
    ("aim", "*input/aim/pose"),
    ("haptic", "*output/haptic"),
];

/// Turns on, in `enable`, each extension of [`EXTENSION_PROFILES`] that `offered` has, and
/// returns the profiles that are then allowed. The `openxr` crate names these extensions as
/// fields, so each is matched by name here.
pub fn enable_extension_profiles(
    offered: &xr::ExtensionSet,
    enable: &mut xr::ExtensionSet,
) -> Vec<&'static str> {
    let mut on = Vec::new();
    for (name, profile, _) in &EXTENSION_PROFILES {
        let (have, flag) = match *name {
            "XR_EXT_hp_mixed_reality_controller" => (
                offered.ext_hp_mixed_reality_controller,
                &mut enable.ext_hp_mixed_reality_controller,
            ),
            "XR_HTC_vive_cosmos_controller_interaction" => (
                offered.htc_vive_cosmos_controller_interaction,
                &mut enable.htc_vive_cosmos_controller_interaction,
            ),
            "XR_HTC_vive_focus3_controller_interaction" => (
                offered.htc_vive_focus3_controller_interaction,
                &mut enable.htc_vive_focus3_controller_interaction,
            ),
            "XR_BD_controller_interaction" => (
                offered.bd_controller_interaction,
                &mut enable.bd_controller_interaction,
            ),
            "XR_META_touch_controller_plus" => (
                offered.meta_touch_controller_plus,
                &mut enable.meta_touch_controller_plus,
            ),
            "XR_FB_touch_controller_pro" => (
                offered.fb_touch_controller_pro,
                &mut enable.fb_touch_controller_pro,
            ),
            _ => continue,
        };
        if have {
            *flag = true;
            on.push(*profile);
        }
    }
    on
}

impl Controls {
    pub fn new(instance: &xr::Instance) -> Result<Self, XrError> {
        let set = instance
            .create_action_set("gameplay", "Gameplay", 0)
            .map_err(act_err)?;
        let hand_paths = [
            path(instance, "/user/hand/left")?,
            path(instance, "/user/hand/right")?,
        ];
        let hp = &hand_paths;
        let c = Controls {
            trigger: set.create_action("trigger", "Trigger", hp).map_err(act_err)?,
            squeeze: set.create_action("squeeze", "Grip", hp).map_err(act_err)?,
            stick: set
                .create_action("thumbstick", "Thumbstick", hp)
                .map_err(act_err)?,
            stick_click: set
                .create_action("thumbstick_click", "Thumbstick click", hp)
                .map_err(act_err)?,
            primary: set
                .create_action("primary", "Primary button", hp)
                .map_err(act_err)?,
            secondary: set
                .create_action("secondary", "Secondary button", hp)
                .map_err(act_err)?,
            menu: set.create_action("menu", "Menu", hp).map_err(act_err)?,
            bumper: set.create_action("bumper", "Bumper", hp).map_err(act_err)?,
            button_x: set.create_action("button_x", "X button", hp).map_err(act_err)?,
            button_y: set.create_action("button_y", "Y button", hp).map_err(act_err)?,
            dpad_left: set
                .create_action("dpad_left", "D-pad left", hp)
                .map_err(act_err)?,
            dpad_right: set
                .create_action("dpad_right", "D-pad right", hp)
                .map_err(act_err)?,
            grip: set
                .create_action("grip_pose", "Hand grip pose", hp)
                .map_err(act_err)?,
            aim: set
                .create_action("aim_pose", "Hand aim pose", hp)
                .map_err(act_err)?,
            haptic: set.create_action("haptic", "Vibration", hp).map_err(act_err)?,
            set,
            hand_paths,
            gaze: None,
            refused_profiles: Vec::new(),
            families: [0; 2],
        };
        Ok(c)
    }

    /// Suggests bindings for every known controller family. A family the runtime does not
    /// know is skipped and reported, never fatal.
    /// `frame_profile` adds the Steam Frame controller and `extension_profiles` the families
    /// of [`EXTENSION_PROFILES`] whose extension is on; the other families are the fallback
    /// the runtime picks from when it has no better match.
    pub fn suggest(
        &mut self,
        instance: &xr::Instance,
        frame_profile: bool,
        extension_profiles: &[&str],
    ) -> Result<(), XrError> {
        let frame = frame_profile.then_some((FRAME_PROFILE.0, FRAME_PROFILE.1));
        let extra = EXTENSION_PROFILES
            .iter()
            .filter(|(_, p, _)| extension_profiles.contains(p))
            .map(|(_, p, list)| (*p, *list));
        let all = PROFILES
            .iter()
            .map(|(p, list)| (*p, *list))
            .chain(frame)
            .chain(extra);
        for (profile, list) in all {
            let mut bindings = Vec::new();
            for (action, spec) in list {
                let (hands, suffix): (&[&str], &str) = if let Some(s) = spec.strip_prefix('*') {
                    (&HANDS, s)
                } else if let Some(s) = spec.strip_prefix("L:") {
                    (&HANDS[..1], s)
                } else if let Some(s) = spec.strip_prefix("R:") {
                    (&HANDS[1..], s)
                } else {
                    continue;
                };
                for hand in hands {
                    let p = path(instance, &format!("/user/hand/{hand}/{suffix}"))?;
                    bindings.push(match *action {
                        "trigger" => xr::Binding::new(&self.trigger, p),
                        "squeeze" => xr::Binding::new(&self.squeeze, p),
                        "stick" => xr::Binding::new(&self.stick, p),
                        "stick_click" => xr::Binding::new(&self.stick_click, p),
                        "primary" => xr::Binding::new(&self.primary, p),
                        "secondary" => xr::Binding::new(&self.secondary, p),
                        "menu" => xr::Binding::new(&self.menu, p),
                        "bumper" => xr::Binding::new(&self.bumper, p),
                        "button_x" => xr::Binding::new(&self.button_x, p),
                        "button_y" => xr::Binding::new(&self.button_y, p),
                        "dpad_left" => xr::Binding::new(&self.dpad_left, p),
                        "dpad_right" => xr::Binding::new(&self.dpad_right, p),
                        "grip" => xr::Binding::new(&self.grip, p),
                        "aim" => xr::Binding::new(&self.aim, p),
                        _ => xr::Binding::new(&self.haptic, p),
                    });
                }
            }
            let pp = path(instance, profile)?;
            if instance
                .suggest_interaction_profile_bindings(pp, &bindings)
                .is_err()
            {
                self.refused_profiles.push(profile.to_string());
            }
        }
        Ok(())
    }

    /// Adds the eye gaze action; call before [`Self::attach`], with the extension on. A runtime
    /// that refuses it leaves the game without gaze, as one that does not offer it.
    pub fn add_gaze(&mut self, instance: &xr::Instance) {
        let make = || -> Result<GazeAction, XrError> {
            let set = instance
                .create_action_set("eye_gaze", "Eye gaze", 0)
                .map_err(act_err)?;
            let pose = set
                .create_action("gaze_pose", "Where you look", &[])
                .map_err(act_err)?;
            let profile = path(instance, GAZE_PROFILE)?;
            let binding = xr::Binding::new(&pose, path(instance, "/user/eyes_ext/input/gaze_ext/pose")?);
            instance
                .suggest_interaction_profile_bindings(profile, &[binding])
                .map_err(act_err)?;
            Ok(GazeAction { set, pose })
        };
        match make() {
            Ok(g) => self.gaze = Some(g),
            Err(_) => self.refused_profiles.push(GAZE_PROFILE.to_string()),
        }
    }

    pub fn has_gaze(&self) -> bool {
        self.gaze.is_some()
    }

    /// Where the player looks at `time`, in `base` space. `synced` is whether this frame's
    /// [`Self::read`] had gaze on, `focused` whether the runtime gives this session its input.
    pub fn gaze<G: xr::Graphics>(
        &self,
        session: &xr::Session<G>,
        spaces: &Spaces,
        base: &xr::Space,
        time: xr::Time,
        synced: bool,
        focused: bool,
    ) -> Gaze {
        let (Some(action), Some(space)) = (&self.gaze, &spaces.gaze) else {
            return Gaze::none(GazeStatus::NotOffered);
        };
        if !synced {
            return Gaze::none(GazeStatus::Off);
        }
        // Without focus every action reads as inactive, which says nothing about the eyes.
        if !focused {
            return Gaze::none(GazeStatus::Lost);
        }
        let active = action.pose.is_active(session, xr::Path::NULL).unwrap_or(false);
        gaze_from(active, space.locate(base, time).ok())
    }

    /// Reads which controller is in each hand. Call when the runtime reports an
    /// interaction profile change; a hand whose profile cannot be read counts as none.
    pub fn profiles_changed<G: xr::Graphics>(&mut self, instance: &xr::Instance, session: &xr::Session<G>) {
        for (i, hand) in self.hand_paths.iter().enumerate() {
            let profile = session
                .current_interaction_profile(*hand)
                .ok()
                .filter(|p| *p != xr::Path::NULL)
                .and_then(|p| instance.path_to_string(p).ok());
            self.families[i] = profile.map_or(0, |p| controller::number(&p));
        }
    }

    pub fn attach<G: xr::Graphics>(
        &self,
        session: &xr::Session<G>,
        hand_tracking: bool,
    ) -> Result<Spaces, XrError> {
        let e = |e: xr::sys::Result| XrError::new(codes::SESSION, format!("input setup: {e}"));
        match &self.gaze {
            Some(g) => session.attach_action_sets(&[&self.set, &g.set]),
            None => session.attach_action_sets(&[&self.set]),
        }
        .map_err(e)?;
        let space = |a: &xr::Action<xr::Posef>, i: usize| {
            a.create_space(session, self.hand_paths[i], xr::Posef::IDENTITY)
                .map_err(e)
        };
        let hands = if hand_tracking {
            match (
                session.create_hand_tracker(xr::Hand::LEFT),
                session.create_hand_tracker(xr::Hand::RIGHT),
            ) {
                (Ok(l), Ok(r)) => Some([l, r]),
                _ => None,
            }
        } else {
            None
        };
        Ok(Spaces {
            grip: [space(&self.grip, 0)?, space(&self.grip, 1)?],
            aim: [space(&self.aim, 0)?, space(&self.aim, 1)?],
            view: session
                .create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY)
                .map_err(e)?,
            gaze: match &self.gaze {
                Some(g) => Some(
                    g.pose
                        .create_space(session, xr::Path::NULL, xr::Posef::IDENTITY)
                        .map_err(e)?,
                ),
                None => None,
            },
            hands,
        })
    }

    /// Syncs the actions and reads every input and pose at `time` (in `base` space), as
    /// events for `tick`. Only inputs that changed since `last` are returned. `gaze` syncs
    /// the eye gaze action too, which [`Self::gaze`] then reads.
    #[allow(clippy::too_many_arguments)]
    pub fn read<G: xr::Graphics>(
        &self,
        session: &xr::Session<G>,
        spaces: &Spaces,
        base: &xr::Space,
        time: xr::Time,
        tick: u64,
        last: &mut BTreeMap<String, f32>,
        gaze: bool,
    ) -> Reading {
        let mut out = Reading::default();
        let synced = match self.gaze.as_ref().filter(|_| gaze) {
            Some(g) => session.sync_actions(&[(&self.set).into(), (&g.set).into()]),
            None => session.sync_actions(&[(&self.set).into()]),
        };
        if synced.is_err() {
            return out;
        }
        for (i, hand) in HANDS.iter().enumerate() {
            let sub = self.hand_paths[i];
            let f = |a: &xr::Action<f32>| a.state(session, sub).map(|s| s.current_state).unwrap_or(0.0);
            let b = |a: &xr::Action<bool>| {
                a.state(session, sub)
                    .map(|s| if s.current_state { 1.0 } else { 0.0 })
                    .unwrap_or(0.0)
            };
            let stick = self
                .stick
                .state(session, sub)
                .map(|s| s.current_state)
                .unwrap_or(xr::Vector2f { x: 0.0, y: 0.0 });
            let values = [
                ("trigger", f(&self.trigger)),
                ("squeeze", f(&self.squeeze)),
                ("thumbstick_x", stick.x),
                ("thumbstick_y", stick.y),
                ("thumbstick_click", b(&self.stick_click)),
                ("primary", b(&self.primary)),
                ("secondary", b(&self.secondary)),
                ("menu", b(&self.menu)),
                ("bumper", b(&self.bumper)),
                ("button_x", b(&self.button_x)),
                ("button_y", b(&self.button_y)),
                ("dpad_left", b(&self.dpad_left)),
                ("dpad_right", b(&self.dpad_right)),
            ];
            for (name, v) in values {
                put(last, &mut out.events, input(tick, format!("xr:{hand}/{name}"), v));
            }
            let h = if i == 0 { Hand::Left } else { Hand::Right };
            put(
                last,
                &mut out.events,
                direct(tick, controller::key(h), f32::from(self.families[i])),
            );

            // Hand tracking: joints for drawing, pinch as an input, the palm as a fallback
            // grip and aim when no controller is tracked.
            let mut palm: Option<Pose> = None;
            let mut pinch = 0.0;
            if let Some(trackers) = &spaces.hands
                && let Ok(Some(joints)) = base.locate_hand_joints(&trackers[i], time)
                && let Some(hand) = hand_from_joints(&joints)
            {
                pinch = hand.pinch;
                palm = Some(hand.palm);
                out.joints[i] = Some(hand.joints);
            }
            put(
                last,
                &mut out.events,
                input(tick, format!("xr:{hand}/pinch"), pinch),
            );

            let (grip_src, aim_src) = if i == 0 {
                (XrSource::LeftGrip, XrSource::LeftAim)
            } else {
                (XrSource::RightGrip, XrSource::RightAim)
            };
            let mut grip = locate(&spaces.grip[i], base, time);
            let mut aim = locate(&spaces.aim[i], base, time);
            if !grip.tracked
                && let Some(p) = palm
            {
                grip = p;
                aim = p;
            }
            out.tracked_sources += usize::from(grip.tracked);
            for (src, p) in [(grip_src, grip), (aim_src, aim)] {
                for ev in pose::events(tick, src, &p) {
                    put(last, &mut out.events, ev);
                }
            }
        }
        let head = locate(&spaces.view, base, time);
        out.tracked_sources += usize::from(head.tracked);
        for ev in pose::events(tick, XrSource::Head, &head) {
            put(last, &mut out.events, ev);
        }
        out
    }

    /// Sends vibration requests to the controllers.
    pub fn vibrate<G: xr::Graphics>(&self, session: &xr::Session<G>, pulses: &[HapticPulse]) {
        for p in pulses {
            let i = match p.hand {
                Hand::Left => 0,
                Hand::Right => 1,
            };
            let ns = (p.seconds.max(0.0) * 1e9) as i64;
            let event = xr::HapticVibration::new()
                .amplitude(p.amplitude.clamp(0.0, 1.0))
                .duration(xr::Duration::from_nanos(ns))
                .frequency(xr::FREQUENCY_UNSPECIFIED);
            let _ = self.haptic.apply_feedback(session, self.hand_paths[i], &event);
        }
    }
}

/// What one tracked hand gives this frame.
pub struct HandReading {
    /// 0 when thumb and index tips are 3.5 cm or more apart, 1 at 1.5 cm or closer, in steps
    /// of 0.01 so tiny tracking noise does not make new input events.
    pub pinch: f32,
    /// The palm joint, used as grip and aim when no controller is tracked.
    pub palm: Pose,
    pub joints: HandJoints,
}

/// Pinch strength for a thumb-tip to index-tip distance in metres.
pub fn pinch_strength(distance: f32) -> f32 {
    let v = ((0.035 - distance) / 0.02).clamp(0.0, 1.0);
    (v * 100.0).round() / 100.0
}

/// Reads one hand's located joints (`XR_EXT_hand_tracking` order). `None` unless every joint
/// has a valid position and orientation, so a half-lost hand never grabs or drops.
pub fn hand_from_joints(joints: &[xr::HandJointLocation]) -> Option<HandReading> {
    let valid = |j: &xr::HandJointLocation| {
        j.location_flags
            .contains(xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID)
    };
    if joints.len() < xr::HAND_JOINT_COUNT || !joints.iter().all(valid) {
        return None;
    }
    let p = |j: xr::HandJoint| joints[j.into_raw() as usize].pose.position;
    let (thumb, index) = (p(xr::HandJoint::THUMB_TIP), p(xr::HandJoint::INDEX_TIP));
    let d = ((thumb.x - index.x).powi(2) + (thumb.y - index.y).powi(2) + (thumb.z - index.z).powi(2)).sqrt();
    Some(HandReading {
        pinch: pinch_strength(d),
        palm: to_pose(&joints[xr::HandJoint::PALM.into_raw() as usize].pose, true),
        joints: HandJoints {
            positions: joints
                .iter()
                .map(|j| [j.pose.position.x, j.pose.position.y, j.pose.position.z])
                .collect(),
            radii: joints.iter().map(|j| j.radius).collect(),
        },
    })
}

fn input(tick: u64, name: String, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: Some(name),
        action: None,
        value,
        ..InputEvent::default()
    }
}

/// Queues `ev` unless its input or action already has this value.
fn direct(tick: u64, action: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: None,
        action: Some(action.to_string()),
        value,
        ..InputEvent::default()
    }
}

fn put(last: &mut BTreeMap<String, f32>, events: &mut Vec<InputEvent>, ev: InputEvent) {
    // Every event names an input or an action; one with neither is dropped.
    let Some(name) = ev.input.as_ref().or(ev.action.as_ref()).cloned() else {
        return;
    };
    if last.get(&name) != Some(&ev.value) {
        last.insert(name, ev.value);
        events.push(ev);
    }
}

pub fn to_pose(p: &xr::Posef, tracked: bool) -> Pose {
    use engine_core::spatial::{Quat, Vec3};
    Pose {
        position: Vec3::new(p.position.x, p.position.y, p.position.z),
        rotation: Quat {
            x: p.orientation.x,
            y: p.orientation.y,
            z: p.orientation.z,
            w: p.orientation.w,
        },
        tracked,
    }
}

const GAZE_PROFILE: &str = "/interaction_profiles/ext/eye_gaze_interaction";

/// The gaze a runtime's answers amount to. Only a fully tracked pose counts: the extension
/// allows a poorer one without the tracked bits, which it says not to aim with.
pub fn gaze_from(active: bool, located: Option<xr::SpaceLocation>) -> Gaze {
    if !active {
        return Gaze::none(GazeStatus::NotGiven);
    }
    let all = xr::SpaceLocationFlags::POSITION_VALID
        | xr::SpaceLocationFlags::ORIENTATION_VALID
        | xr::SpaceLocationFlags::POSITION_TRACKED
        | xr::SpaceLocationFlags::ORIENTATION_TRACKED;
    match located {
        Some(l) if l.location_flags.contains(all) => {
            let (p, q) = (l.pose.position, l.pose.orientation);
            let forward = glam::Quat::from_xyzw(q.x, q.y, q.z, q.w) * glam::Vec3::NEG_Z;
            Gaze::tracked([p.x, p.y, p.z], forward.to_array())
        }
        _ => Gaze::none(GazeStatus::Lost),
    }
}

fn locate(space: &xr::Space, base: &xr::Space, time: xr::Time) -> Pose {
    match space.locate(base, time) {
        Ok(l) => {
            let ok = l
                .location_flags
                .contains(xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID);
            to_pose(&l.pose, ok)
        }
        Err(_) => Pose::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up open right hand: joints spread along +X, palm 10 cm up, all valid.
    fn hand(thumb_to_index: f32) -> Vec<xr::HandJointLocation> {
        let flags = xr::SpaceLocationFlags::POSITION_VALID
            | xr::SpaceLocationFlags::ORIENTATION_VALID
            | xr::SpaceLocationFlags::POSITION_TRACKED
            | xr::SpaceLocationFlags::ORIENTATION_TRACKED;
        let mut j: Vec<xr::HandJointLocation> = (0..xr::HAND_JOINT_COUNT)
            .map(|k| xr::HandJointLocation {
                location_flags: flags,
                pose: xr::Posef {
                    orientation: xr::Quaternionf {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: 1.0,
                    },
                    position: xr::Vector3f {
                        x: 0.01 * k as f32,
                        y: 1.0,
                        z: -0.3,
                    },
                },
                radius: 0.008,
            })
            .collect();
        let at = |j: xr::HandJoint| j.into_raw() as usize;
        j[at(xr::HandJoint::PALM)].pose.position = xr::Vector3f {
            x: 0.2,
            y: 1.1,
            z: -0.3,
        };
        let thumb = j[at(xr::HandJoint::THUMB_TIP)].pose.position;
        j[at(xr::HandJoint::INDEX_TIP)].pose.position = xr::Vector3f {
            x: thumb.x,
            y: thumb.y + thumb_to_index,
            z: thumb.z,
        };
        j
    }

    #[test]
    fn every_extension_profile_is_enabled_when_offered_and_has_a_family() {
        let mut offered = xr::ExtensionSet::default();
        assert!(enable_extension_profiles(&offered, &mut xr::ExtensionSet::default()).is_empty());
        offered.ext_hp_mixed_reality_controller = true;
        offered.htc_vive_cosmos_controller_interaction = true;
        offered.htc_vive_focus3_controller_interaction = true;
        offered.bd_controller_interaction = true;
        offered.meta_touch_controller_plus = true;
        offered.fb_touch_controller_pro = true;
        let mut enable = xr::ExtensionSet::default();
        let on = enable_extension_profiles(&offered, &mut enable);
        assert_eq!(on.len(), EXTENSION_PROFILES.len());
        assert!(enable.fb_touch_controller_pro && enable.ext_hp_mixed_reality_controller);
        for p in on {
            assert_ne!(controller::number(p), 0, "{p}");
        }
    }

    #[test]
    fn a_gaze_is_told_apart_from_none_given_and_from_a_poor_one() {
        let all = xr::SpaceLocationFlags::POSITION_VALID
            | xr::SpaceLocationFlags::ORIENTATION_VALID
            | xr::SpaceLocationFlags::POSITION_TRACKED
            | xr::SpaceLocationFlags::ORIENTATION_TRACKED;
        // Turned a quarter left about +Y: looking along -X.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let at = |location_flags| xr::SpaceLocation {
            location_flags,
            pose: xr::Posef {
                orientation: xr::Quaternionf {
                    x: 0.0,
                    y: half,
                    z: 0.0,
                    w: half,
                },
                position: xr::Vector3f {
                    x: 0.0,
                    y: 1.6,
                    z: 0.0,
                },
            },
        };
        let status = |active, l| gaze_from(active, l).status;
        assert_eq!(status(false, Some(at(all))), GazeStatus::NotGiven);
        assert_eq!(status(true, None), GazeStatus::Lost);
        let poor = xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID;
        assert_eq!(status(true, Some(at(poor))), GazeStatus::Lost);
        let g = gaze_from(true, Some(at(all)));
        assert_eq!(g.status, GazeStatus::Tracked);
        assert_eq!(g.origin, [0.0, 1.6, 0.0]);
        assert!((g.direction[0] + 1.0).abs() < 1e-6 && g.direction[2].abs() < 1e-6);
    }

    #[test]
    fn every_binding_names_a_known_action_and_hand() {
        let actions = [
            "trigger",
            "squeeze",
            "stick",
            "stick_click",
            "primary",
            "secondary",
            "menu",
            "bumper",
            "button_x",
            "button_y",
            "dpad_left",
            "dpad_right",
            "grip",
            "aim",
            "haptic",
        ];
        let lists = PROFILES
            .iter()
            .map(|(p, l)| (*p, *l))
            .chain([FRAME_PROFILE])
            .chain(EXTENSION_PROFILES.iter().map(|(_, p, l)| (*p, *l)));
        for (p, list) in lists {
            assert_ne!(controller::number(p), 0, "{p}");
            for (a, spec) in list {
                assert!(actions.contains(a), "{p} {a}");
                assert!(
                    ["*", "L:", "R:"].iter().any(|h| spec.starts_with(h)),
                    "{p} {spec}"
                );
            }
        }
    }

    #[test]
    fn pinch_follows_the_thumb_to_index_distance() {
        let pinch = |d| hand_from_joints(&hand(d)).unwrap().pinch;
        assert_eq!(pinch(0.08), 0.0, "open hand");
        assert_eq!(pinch(0.035), 0.0, "fingers apart");
        assert_eq!(pinch(0.025), 0.5, "half way");
        assert_eq!(pinch(0.01), 1.0, "tips touching");
        assert!(
            pinch(0.02) > engine_core::actions::PRESSED,
            "a firm pinch presses grab"
        );
        assert!(
            pinch(0.03) < engine_core::actions::PRESSED,
            "a light pinch does not"
        );
    }

    #[test]
    fn small_tracking_noise_makes_no_new_value() {
        assert_eq!(pinch_strength(0.0250), pinch_strength(0.02502));
    }

    #[test]
    fn the_palm_is_the_hand_pose() {
        let r = hand_from_joints(&hand(0.05)).unwrap();
        assert!(r.palm.tracked);
        let p = r.palm.position;
        assert_eq!([p.x, p.y, p.z], [0.2, 1.1, -0.3]);
        assert_eq!(r.joints.positions.len(), xr::HAND_JOINT_COUNT);
        assert_eq!(r.joints.radii[0], 0.008);
    }

    #[test]
    fn a_partly_lost_hand_reads_as_no_hand() {
        let mut j = hand(0.01);
        j[xr::HandJoint::INDEX_TIP.into_raw() as usize].location_flags =
            xr::SpaceLocationFlags::POSITION_VALID;
        assert!(hand_from_joints(&j).is_none());
        assert!(hand_from_joints(&j[..10]).is_none());
    }
}
