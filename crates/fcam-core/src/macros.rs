//! A machine's own moves out of the work (FCam 0.49.0): the lines written before each tool
//! change (`G53 G0 Z0`: up to the machine's top, whatever the work offset) and at the end of the
//! program (park: up, then aside, in machine coordinates `G53 G0 X500 Y-200` or in the work
//! offset `G0 X500 Y-200`).
//!
//! The lines are the control's own language, so FCam only lets through what it can vouch for:
//!
//! - G-code: a move in machine coordinates (`G53` with `G0`, any of X, Y, Z), then rapids in
//!   X and Y only, once a `G53` line has taken Z up. Codes that need no move (`M5`, `M9`, `G49`)
//!   pass. A feed move, an arc, incremental or reference moves (`G91`, `G28`, `G30`), a spindle
//!   start, a program end, and a Z move in the work offset are refused: they could run into the
//!   part, and FCam's read-back could not follow them.
//! - Klartext: `L … R0 FMAX M91` (or `M92`) in machine coordinates, then `L X… Y… R0 FMAX` in X and
//!   Y only, once an `M91`/`M92` line has taken Z up.
//!
//! Each macro that takes Z up leaves the tool above everything: the next operation then goes
//! across in X and Y first and comes down last.

use crate::post::Language;
use crate::{CamError, Result};

/// Most lines of one macro.
pub const MAX_MACRO_LINES: usize = 8;
/// Longest line of a macro.
pub const MAX_MACRO_LINE: usize = 120;

fn refuse(which: &str, line: &str, why: impl std::fmt::Display) -> CamError {
    CamError::Invalid(format!("{which}: `{line}` {why}"))
}

/// Checks the macro `lines` named `which` (for the message) for a control speaking `language`.
/// Returns whether it takes Z up in machine coordinates, so the tool is above everything after it.
pub fn check_macro(which: &str, lines: &[String], language: Language) -> Result<bool> {
    if lines.len() > MAX_MACRO_LINES {
        return Err(CamError::Invalid(format!("{which}: at most {MAX_MACRO_LINES} lines")));
    }
    let mut raised = false;
    for line in lines {
        let text = line.trim();
        if text.is_empty() || text.len() > MAX_MACRO_LINE || text.chars().any(char::is_control) || text.contains('{') {
            return Err(refuse(which, text, format!("is empty, longer than {MAX_MACRO_LINE} characters or has control characters or `{{`")));
        }
        let up = match language {
            Language::GCode => gcode_line(which, text, raised)?,
            Language::Klartext => klartext_line(which, text, raised)?,
        };
        raised |= up;
    }
    Ok(raised)
}

/// One G-code line: whether it takes Z up in machine coordinates.
fn gcode_line(which: &str, text: &str, raised: bool) -> Result<bool> {
    let words = crate::gcode::words(text, 1).map_err(|e| refuse(which, text, e))?;
    let mut machine = false;
    let mut rapid = false;
    for &(c, v) in &words {
        let code = (v * 10.0).round() as i64;
        match (c, code) {
            ('G', 530) => machine = true,
            ('G', 0) => rapid = true,
            // Plane, units, compensation and cycles off, absolute: no move.
            ('G', 170 | 210 | 400 | 490 | 800 | 900) => {}
            ('G', _) => return Err(refuse(which, text, "may only move in rapid (G0), in machine coordinates (G53)")),
            // Spindle stop, coolant, orient, optional stop: no move.
            ('M', 0 | 10 | 50 | 70 | 80 | 90 | 190) => {}
            ('M', _) => return Err(refuse(which, text, "may stop the spindle and the coolant (M5, M9) but not start them or end the program")),
            ('X' | 'Y' | 'Z', _) => {}
            ('N', _) => {}
            _ => return Err(refuse(which, text, format!("has `{c}`, which a macro does not need"))),
        }
    }
    let has = |letter: char| words.iter().any(|(c, _)| *c == letter);
    let axes = has('X') || has('Y') || has('Z');
    if !axes {
        return Ok(false);
    }
    if !rapid {
        return Err(refuse(which, text, "moves without G0: write `G53 G0 …`"));
    }
    if machine {
        return Ok(has('Z'));
    }
    if has('Z') {
        return Err(refuse(which, text, "moves Z in the work offset: write `G53 G0 Z…`"));
    }
    if !raised {
        return Err(refuse(which, text, "moves across before Z is up: first `G53 G0 Z…`"));
    }
    Ok(false)
}

/// One Klartext line: whether it takes Z up in machine coordinates.
fn klartext_line(which: &str, text: &str, raised: bool) -> Result<bool> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.first() != Some(&"L") {
        return Err(refuse(which, text, "is no straight move `L … R0 FMAX`"));
    }
    let mut machine = false;
    let (mut fmax, mut r0) = (false, false);
    let mut axes = Vec::new();
    for w in &words[1..] {
        match *w {
            "FMAX" => fmax = true,
            "R0" => r0 = true,
            "M91" | "M92" => machine = true,
            "M5" | "M9" => {}
            w if w.len() > 1 && "XYZ".contains(&w[..1]) && w[1..].parse::<f64>().is_ok_and(f64::is_finite) => axes.push(&w[..1]),
            other => return Err(refuse(which, text, format!("has `{other}`, which a macro does not need"))),
        }
    }
    if !(fmax && r0) {
        return Err(refuse(which, text, "must move in rapid without compensation: `R0 FMAX`"));
    }
    if axes.is_empty() {
        return Err(refuse(which, text, "moves no axis"));
    }
    let z = axes.contains(&"Z");
    if machine {
        return Ok(z);
    }
    if z {
        return Err(refuse(which, text, "moves Z in the preset: add `M91`"));
    }
    if !raised {
        return Err(refuse(which, text, "moves across before Z is up: first `L Z… R0 FMAX M91`"));
    }
    Ok(false)
}

/// Splits what a form field holds (lines separated by `|`) into lines.
pub fn macro_lines(text: &str) -> Vec<String> {
    text.split('|').map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_macro_moves_up_in_machine_coordinates_first_then_across() {
        let g = Language::GCode;
        assert!(check_macro("park", &lines(&["G53 G0 Z0"]), g).unwrap());
        assert!(check_macro("park", &lines(&["M5", "G53 G0 Z0", "G53 G0 X500 Y-200"]), g).unwrap());
        // Aside in the work offset, once Z is up: a big machine need not travel to its end.
        assert!(check_macro("park", &lines(&["G53 G0 Z0", "G0 X500 Y-200"]), g).unwrap());
        assert!(check_macro("park", &lines(&["G53 G0 Z-5", "G0 X0"]), g).unwrap());
        assert!(!check_macro("park", &[], g).unwrap());
        for wrong in [
            &["G0 X500 Y-200"][..],
            &["G0 Z50"],
            &["G53 G1 Z0 F500"],
            &["G53 Z0"],
            &["G28 G91 Z0"],
            &["G53 G0 Z0", "G2 X1 Y1 I1"],
            &["G53 G0 Z0", "M30"],
            &["M3 S1000"],
            &["G53 G0 Z0", "T2 M6"],
            &["G53 G0 Z{z}"],
            &["G53 G0 Z0 (", "x"],
        ] {
            assert!(check_macro("park", &lines(wrong), g).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_klartext_macro_moves_up_with_m91_first() {
        let k = Language::Klartext;
        assert!(check_macro("park", &lines(&["L Z+0 R0 FMAX M91"]), k).unwrap());
        assert!(check_macro("park", &lines(&["L Z-5 R0 FMAX M91", "L X+500 Y-200 R0 FMAX M91"]), k).unwrap());
        assert!(check_macro("park", &lines(&["L Z+0 R0 FMAX M91", "L X+500 Y-200 R0 FMAX"]), k).unwrap());
        for wrong in
            [&["L Z+50 R0 FMAX"][..], &["L X+500 R0 FMAX"], &["L Z+0 R0 F500 M91"], &["L Z+0 RL FMAX M91"], &["TOOL CALL 2 Z"], &["CC X+0 Y+0"]]
        {
            assert!(check_macro("park", &lines(wrong), k).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_form_field_holds_the_lines_separated_by_bars() {
        assert_eq!(macro_lines(" G53 G0 Z0 | G53 G0 X500 Y-200 |"), lines(&["G53 G0 Z0", "G53 G0 X500 Y-200"]));
        assert!(macro_lines("  ").is_empty());
    }
}
