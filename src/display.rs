//! Second screen: which display of a phone an action goes to.
//!
//! With **Show: Second screen** (scrcpy 3.0+, `--new-display`) a phone's mirror window shows
//! a new virtual display on the phone instead of its own screen. scrcpy logs the new
//! display's number (`[server] INFO: New display: 1920x1080/240 (id=2)`). It is read from the
//! mirror's log the first time an action needs it, then kept; nothing runs while idle.
//!
//! Actions then go to that display: `input -d <id>`, `am start --display <id>`, a UI dump
//! after moving Android's focus there, and screenshots copied from the mirror window
//! (`screencap` can't take a picture of a virtual display on every Android version).
//! When a second screen is open but an action is for the phone's own screen, display 0 is
//! named instead, so key presses and text don't follow Android's focus to the second screen.
//!
//! Automations, the MCP server and the command line can ask for `main` or `second` with
//! [`choose`]; otherwise each phone follows what its mirror shows ([`DisplayTarget::Auto`]).

use crate::{active_sessions, MirrorSession};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Which screen of a phone actions go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayTarget {
    /// Whatever the phone's mirror shows: its second screen when one is open, otherwise
    /// its own screen.
    #[default]
    Auto,
    /// The phone's own screen, even when its mirror shows a second screen.
    Main,
    /// The second screen the phone's mirror shows. An error when none is open.
    Second,
}

impl DisplayTarget {
    pub const ALL: [DisplayTarget; 3] = [
        DisplayTarget::Auto,
        DisplayTarget::Main,
        DisplayTarget::Second,
    ];

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "" | "auto" | "mirror" => Ok(Self::Auto),
            "main" | "phone" | "screen" => Ok(Self::Main),
            "second" | "second_screen" | "new_display" => Ok(Self::Second),
            other => Err(format!(
                "Unknown display '{other}'. Use main (the phone's own screen), second (its second screen) or auto (whatever its mirror shows)."
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Main => "main",
            Self::Second => "second",
        }
    }

    /// Words for the app.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "What the mirror shows",
            Self::Main => "Phone's own screen",
            Self::Second => "Second screen",
        }
    }

    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// A second screen (virtual display) scrcpy opened on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondScreen {
    /// Android's display number, for `input -d` and `am start --display`.
    pub id: u32,
    pub width: u32,
    pub height: u32,
}

impl SecondScreen {
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// A virtual display doesn't turn: wider than tall means sideways.
    pub fn landscape(&self) -> bool {
        self.width > self.height
    }
}

/// The last second screen named in a scrcpy log
/// (`[server] INFO: New display: 1920x1080/240 (id=2)`).
pub fn parse_new_display(log: &str) -> Option<SecondScreen> {
    log.lines().rev().find_map(|line| {
        let rest = line.split_once("New display: ")?.1;
        let (size, rest) = rest.split_once('/')?;
        let (w, h) = size.split_once('x')?;
        let id = rest.split_once("(id=")?.1.split_once(')')?.0;
        Some(SecondScreen {
            id: id.trim().parse().ok()?,
            width: w.trim().parse().ok()?,
            height: h.trim().parse().ok()?,
        })
    })
}

/// Second screens already read from a log: (serial, scrcpy PID, screen).
static KNOWN: Mutex<Vec<(String, u32, SecondScreen)>> = Mutex::new(Vec::new());

/// scrcpy names the new display about a second after it starts. An action right after a
/// start waits up to this long for it.
const WAIT_FOR_ID: Duration = Duration::from_secs(5);

/// The second screen `session`'s mirror shows, if it shows one. With `wait`, a mirror
/// started in the last few seconds is given time to name it.
pub fn of_session(session: &MirrorSession, wait: bool) -> Option<SecondScreen> {
    if !session.second_screen {
        return None;
    }
    let cached = KNOWN.lock().ok().and_then(|k| {
        k.iter()
            .find(|(serial, pid, _)| *serial == session.serial && *pid == session.pid)
            .map(|k| k.2)
    });
    if cached.is_some() {
        return cached;
    }
    let started = Instant::now();
    loop {
        let found = std::fs::read_to_string(&session.log_path)
            .ok()
            .and_then(|text| parse_new_display(&text));
        if let Some(screen) = found {
            if let Ok(mut k) = KNOWN.lock() {
                k.retain(|(serial, _, _)| *serial != session.serial);
                k.push((session.serial.clone(), session.pid, screen));
            }
            return Some(screen);
        }
        let new_mirror = crate::now_unix().saturating_sub(session.started_at_unix) < 15;
        if !wait || !new_mirror || started.elapsed() >= WAIT_FOR_ID {
            return None;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// The second screen `serial`'s open mirror shows, if any.
pub fn mirrored(serial: &str) -> Option<SecondScreen> {
    active_sessions()
        .into_iter()
        .find(|s| s.serial == serial)
        .and_then(|s| of_session(&s, true))
}

/// Explicit choices that are in force: (token, serial or `None` for every phone, choice).
#[allow(clippy::type_complexity)]
static CHOSEN: Mutex<Vec<(u64, Option<String>, DisplayTarget)>> = Mutex::new(Vec::new());
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// An explicit display choice; it ends when this is dropped.
#[must_use = "the choice ends when this is dropped"]
pub struct Chosen(u64);

/// Sends the actions on `serials` (every phone with `None`) to `target` until the returned
/// value is dropped, from any thread. With two choices for one phone, the newer one wins.
pub fn choose(serials: Option<&[String]>, target: DisplayTarget) -> Chosen {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    if !target.is_auto() {
        if let Ok(mut c) = CHOSEN.lock() {
            match serials {
                Some(list) => c.extend(list.iter().map(|s| (token, Some(s.clone()), target))),
                None => c.push((token, None, target)),
            }
        }
    }
    Chosen(token)
}

impl Drop for Chosen {
    fn drop(&mut self) {
        if let Ok(mut c) = CHOSEN.lock() {
            c.retain(|e| e.0 != self.0);
        }
    }
}

/// The choice in force for `serial` ([`DisplayTarget::Auto`] without one).
pub fn chosen_for(serial: &str) -> DisplayTarget {
    CHOSEN
        .lock()
        .ok()
        .and_then(|c| {
            c.iter()
                .rev()
                .find(|(_, s, _)| s.as_deref().is_none_or(|s| s == serial))
                .map(|e| e.2)
        })
        .unwrap_or_default()
}

/// Where one phone's actions go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Target {
    /// The second screen they go to; `None` for the phone's own screen.
    pub second: Option<SecondScreen>,
    /// The phone has a second screen open (the actions may still go to its own screen).
    pub second_open: bool,
}

/// Printed before the focused display in a UI dump made with [`Target::ui_dump_prefix`].
const FOCUS_MARK: &str = "MP_FOCUS:";

impl Target {
    /// The display to name with `-d` / `--display`. `None` when no second screen is open,
    /// so Android's own default is right (and older phones without `-d` keep working).
    pub fn display_id(&self) -> Option<u32> {
        match self.second {
            Some(s) => Some(s.id),
            None if self.second_open => Some(0),
            None => None,
        }
    }

    /// An `input` command on this display: `input -d 2 tap 10 20`.
    pub fn input(&self, args: &str) -> String {
        match self.display_id() {
            Some(id) => format!("input -d {id} {args}"),
            None => format!("input {args}"),
        }
    }

    /// ` --display 2` for `am start`, or nothing.
    pub fn am_display_flag(&self) -> String {
        self.display_id()
            .map(|id| format!(" --display {id}"))
            .unwrap_or_default()
    }

    /// The screen size to map taps to: the second screen's, or else `phone`.
    pub fn size_or(&self, phone: (u32, u32)) -> (u32, u32) {
        self.second.map_or(phone, |s| s.size())
    }

    /// Whether the screen is sideways: a second screen's own shape, or else `landscape`.
    pub fn landscape_or(&self, landscape: bool) -> bool {
        self.second.map_or(landscape, |s| s.landscape())
    }

    /// Words for the screen, for messages.
    pub fn name(&self) -> &'static str {
        if self.second.is_some() {
            "the second screen"
        } else {
            "the phone's own screen"
        }
    }

    /// Shell commands to run before `uiautomator dump`, which reads the display Android's
    /// focus is on: a key that does nothing (`KEYCODE_UNKNOWN`) on this display moves the
    /// focus there (checked on Android 11), then the focused display is printed so
    /// [`Target::ui_xml`] can check it. Nothing without a second screen open.
    pub fn ui_dump_prefix(&self) -> String {
        match self.display_id() {
            Some(id) => format!(
                "input -d {id} keyevent 0; echo \"{FOCUS_MARK}$(dumpsys input 2>/dev/null | grep -m1 FocusedDisplayId)\"; "
            ),
            None => String::new(),
        }
    }

    /// The XML of a UI dump made after [`Target::ui_dump_prefix`], or a plain error when
    /// Android dumped the other screen.
    pub fn ui_xml<'a>(&self, out: &'a str) -> Result<&'a str, String> {
        let Some(id) = self.display_id() else {
            return Ok(out);
        };
        let Some(rest) = out.strip_prefix(FOCUS_MARK) else {
            return Ok(out);
        };
        let (focus_line, xml) = rest.split_once('\n').unwrap_or((rest, ""));
        let focus = focus_line
            .rsplit(':')
            .next()
            .and_then(|n| n.trim().parse::<i64>().ok());
        match focus {
            Some(f) if f != id as i64 => Err(format!(
                "couldn't read the text of {}: Android kept its focus on the other screen (an empty screen can't take it). Open an app there or touch it once, then try again.",
                self.name()
            )),
            _ => Ok(xml),
        }
    }
}

/// Where `serial`'s actions go now: the explicit choice for it, or what its mirror shows.
pub fn target(serial: &str) -> Result<Target, String> {
    let open = mirrored(serial);
    let second_open = open.is_some();
    match chosen_for(serial) {
        DisplayTarget::Auto => Ok(Target {
            second: open,
            second_open,
        }),
        DisplayTarget::Main => Ok(Target {
            second: None,
            second_open,
        }),
        DisplayTarget::Second => match open {
            Some(s) => Ok(Target {
                second: Some(s),
                second_open,
            }),
            None => Err(no_second_screen(serial)),
        },
    }
}

/// The phone's own screen for `serial`, named as display 0 when a second screen is open.
pub fn main_target(serial: &str) -> Target {
    Target {
        second: None,
        second_open: mirrored(serial).is_some(),
    }
}

/// The message for an action asked to go to a second screen that isn't open.
pub fn no_second_screen(serial: &str) -> String {
    format!(
        "{serial} has no second screen open. Mirror it with Show: Second screen (Settings › Mirroring, or `mirrorpilot start {serial} --show second-screen`), or choose the phone's own screen."
    )
}

/// PNG of a second screen. Copied from its mirror window first (works on every Android
/// version, a few milliseconds); otherwise `screencap -d`, which only some Android versions
/// can do for a virtual display (Android 11 gives a blank picture, which is refused).
pub(crate) fn second_screen_png(serial: &str, screen: SecondScreen) -> Result<Vec<u8>, String> {
    let from_window = crate::fastwatch::mirror_png(serial, screen.size());
    if let Some((png, false)) = &from_window {
        return Ok(png.clone());
    }
    let from_adb = adb_second_screen_png(serial, screen.id);
    match (from_adb, from_window) {
        (Ok(png), _) => Ok(png),
        // The window copy was all dark; with nothing better, that is what the mirror shows.
        (Err(_), Some((png, _))) => Ok(png),
        (Err(e), None) => Err(e),
    }
}

fn adb_second_screen_png(serial: &str, id: u32) -> Result<Vec<u8>, String> {
    let adb = crate::find_adb().ok_or_else(|| "adb not found".to_string())?;
    let out = crate::new_hidden_command(&adb)
        .args([
            "-s",
            serial,
            "exec-out",
            "screencap",
            "-d",
            &id.to_string(),
            "-p",
        ])
        .output()
        .map_err(|e| format!("Failed to capture screenshot: {e}"))?;
    let blank = || {
        crate::imagematch::decode_png_gray(&out.stdout)
            .map(|(g, _)| g.contrast() < 1.0)
            .unwrap_or(true)
    };
    if out.status.success() && crate::is_valid_png(&out.stdout) && !blank() {
        return Ok(out.stdout);
    }
    Err(format!(
        "Couldn't take a picture of {serial}'s second screen: its mirror window is closed or minimised, and this phone's Android can't take one over adb. Keep the mirror window open (it can be behind other windows)."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_new_display_from_a_scrcpy_log() {
        let log = "scrcpy 4.1 <https://github.com/Genymobile/scrcpy>\n\
                   [server] INFO: Device: [Google] google sdk_gphone_x86_64 (Android 11)\n\
                   [server] INFO: New display: 720x1280/256 (id=1)\n\
                   INFO: Renderer: direct3d11\n";
        assert_eq!(
            parse_new_display(log),
            Some(SecondScreen {
                id: 1,
                width: 720,
                height: 1280
            })
        );
        // The last one wins; Windows line ends are fine.
        let log = "[server] INFO: New display: 720x1280/256 (id=1)\r\n[server] INFO: New display: 1920x1080/240 (id=12)\r\n";
        assert_eq!(
            parse_new_display(log),
            Some(SecondScreen {
                id: 12,
                width: 1920,
                height: 1080
            })
        );
        assert_eq!(parse_new_display("INFO: Texture: 720x1280\n"), None);
        assert_eq!(
            parse_new_display("[server] INFO: New display: wide/256 (id=1)"),
            None
        );
    }

    #[test]
    fn display_choices_are_read() {
        assert_eq!(DisplayTarget::parse("main"), Ok(DisplayTarget::Main));
        assert_eq!(DisplayTarget::parse(" Second "), Ok(DisplayTarget::Second));
        assert_eq!(
            DisplayTarget::parse("second-screen"),
            Ok(DisplayTarget::Second)
        );
        assert_eq!(DisplayTarget::parse(""), Ok(DisplayTarget::Auto));
        assert!(DisplayTarget::parse("third").is_err());
        for t in DisplayTarget::ALL {
            assert_eq!(DisplayTarget::parse(t.as_str()), Ok(t));
        }
        assert_eq!(
            serde_json::to_string(&DisplayTarget::Second).unwrap(),
            "\"second\""
        );
    }

    #[test]
    fn commands_name_the_display_only_with_a_second_screen_open() {
        let screen = SecondScreen {
            id: 3,
            width: 1920,
            height: 1080,
        };
        let none = Target::default();
        assert_eq!(none.input("tap 1 2"), "input tap 1 2");
        assert_eq!(none.am_display_flag(), "");
        assert_eq!(none.ui_dump_prefix(), "");
        let second = Target {
            second: Some(screen),
            second_open: true,
        };
        assert_eq!(second.input("tap 1 2"), "input -d 3 tap 1 2");
        assert_eq!(second.am_display_flag(), " --display 3");
        assert_eq!(second.size_or((1080, 2400)), (1920, 1080));
        assert!(second.landscape_or(false));
        assert!(second
            .ui_dump_prefix()
            .starts_with("input -d 3 keyevent 0; "));
        // The phone's own screen while a second screen is open: display 0 by name.
        let main = Target {
            second: None,
            second_open: true,
        };
        assert_eq!(
            main.input("keyevent KEYCODE_BACK"),
            "input -d 0 keyevent KEYCODE_BACK"
        );
        assert_eq!(main.size_or((1080, 2400)), (1080, 2400));
        assert!(!main.landscape_or(false));
    }

    #[test]
    fn ui_dumps_from_the_other_screen_are_refused() {
        let second = Target {
            second: Some(SecondScreen {
                id: 1,
                width: 720,
                height: 1280,
            }),
            second_open: true,
        };
        let ok = "MP_FOCUS:  FocusedDisplayId: 1\n<?xml version='1.0'?><hierarchy/>";
        assert_eq!(second.ui_xml(ok), Ok("<?xml version='1.0'?><hierarchy/>"));
        let wrong = "MP_FOCUS:  FocusedDisplayId: 0\n<?xml version='1.0'?><hierarchy/>";
        assert!(second
            .ui_xml(wrong)
            .unwrap_err()
            .contains("text of the second screen"));
        // Focus unknown (an Android that doesn't print it): the dump is trusted.
        assert_eq!(second.ui_xml("MP_FOCUS:\n<hierarchy/>"), Ok("<hierarchy/>"));
        // No second screen: the output is the XML.
        assert_eq!(Target::default().ui_xml("<hierarchy/>"), Ok("<hierarchy/>"));
    }

    #[test]
    fn explicit_choices_last_while_held() {
        let a = vec!["choice-test-a".to_string()];
        assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Auto);
        {
            let _main = choose(Some(&a), DisplayTarget::Main);
            assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Main);
            assert_eq!(chosen_for("choice-test-b"), DisplayTarget::Auto);
            {
                let _second = choose(Some(&a), DisplayTarget::Second);
                assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Second);
            }
            assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Main);
        }
        assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Auto);
        // Auto adds nothing.
        let _auto = choose(Some(&a), DisplayTarget::Auto);
        assert_eq!(chosen_for("choice-test-a"), DisplayTarget::Auto);
    }
}
