// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Compact Clawd-grade companion `fcode statusline` command.

use fcode_brand::mascot::{ColorMode, Expression, render_statusline};

pub(super) fn cmd_statusline(args: Vec<String>) -> Result<(), String> {
    let mut state = "idle".to_string();
    let mut tick: u64 = 0;
    let mut label = "fcode ready".to_string();
    let mut json_out = false;
    let mut ascii = false;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--state" => state = iter.next().ok_or("--state requires a value")?,
            "--tick" => {
                let raw = iter.next().ok_or("--tick requires an integer")?;
                tick = raw
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --tick: {e}"))?;
            }
            "--label" => label = iter.next().ok_or("--label requires text")?,
            "--json" => json_out = true,
            "--ascii" => ascii = true,
            other => return Err(format!("unknown statusline option `{other}`")),
        }
    }

    let expr = Expression::from_state(&state);
    let color = if ascii || std::env::var_os("NO_COLOR").is_some() {
        ColorMode::Mono
    } else {
        ColorMode::Truecolor
    };
    println!("{}", render_statusline(expr, tick, &label, color, json_out));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statusline_parses_states_and_flags() {
        assert!(
            cmd_statusline(vec![
                "--state".into(),
                "working".into(),
                "--tick".into(),
                "3".into(),
                "--label".into(),
                "compiling".into(),
                "--json".into(),
                "--ascii".into(),
            ])
            .is_ok()
        );
    }
}
