//! Explicit pointing and one-off questions, handled before any planner.
use super::*;
use crate::settings::Vessel;
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn parse_point(goal: &str) -> Option<&str> {
    static LEAD_CTX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)^(?:(?:on|in) (?:the |my )?[^,]{2,32},\s*)").unwrap()
    });
    static POINT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?is)^(?:point (?:to|at|out)|guide me to|circle|highlight|where is|show me where)\s+(?:the\s+)?(.+)$",
        )
        .unwrap()
    });
    let line = crate::controls::command(goal);
    let line = LEAD_CTX.find(line).map_or(line, |m| line[m.end()..].trim_start());
    let text = crate::utterance::tail(line);
    let label = POINT.captures(text)?.get(1)?.as_str().trim();
    let lower = text.to_ascii_lowercase();
    // Preserve existing text selection, drawing and open-ended help requests.
    if lower.starts_with("highlight ")
        || lower.starts_with("circle ")
        || lower.starts_with("where is ")
        || lower.starts_with("show me where ")
    {
        let end = lower.strip_suffix(" is").unwrap_or(&lower);
        if !end.ends_with(" button") && !end.ends_with(" link") {
            return None;
        }
    }
    let label = if lower.starts_with("show me where ") && lower.ends_with(" is") {
        label.get(..label.len().checked_sub(3)?)?.trim()
    } else {
        label
    };
    fn strip_adverbs(mut s: &str) -> &str {
        for adv in [" please", " right now", " for me", " first", " now"] {
            if s.to_ascii_lowercase().ends_with(adv) {
                if let Some(head) = s.get(..s.len() - adv.len()) {
                    let head = head.trim();
                    if !head.is_empty() {
                        s = head;
                        break;
                    }
                }
            }
        }
        s
    }
    let mut trimmed = strip_adverbs(label);
    let lower_label = trimmed.to_ascii_lowercase();
    for suffix in [
        " on whatsapp web",
        " in whatsapp web",
        " on web whatsapp",
        " in web whatsapp",
        " on whatsapp",
        " in whatsapp",
        " in chrome",
        " on chrome",
        " on the left monitor",
        " on the right monitor",
        " on the main monitor",
        " on the left screen",
        " on the right screen",
        " on the main screen",
    ] {
        if lower_label.ends_with(suffix) {
            if let Some(head) = trimmed.get(..trimmed.len() - suffix.len()) {
                let head = head.trim();
                if !head.is_empty() {
                    trimmed = head;
                }
            }
            break;
        }
    }
    trimmed = strip_adverbs(trimmed);
    let lower_trimmed = trimmed.to_ascii_lowercase();
    for noun in [
        " conversation",
        " message",
        " thread",
        " chat",
        " row",
        " item",
        " tab",
    ] {
        if lower_trimmed.ends_with(noun) {
            if let Some(head) = trimmed.get(..trimmed.len() - noun.len()) {
                let head = head.trim();
                if !head.is_empty() {
                    trimmed = head;
                }
            }
            break;
        }
    }
    trimmed = strip_adverbs(trimmed);
    (!trimmed.is_empty()).then_some(trimmed)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PointMatch {
    Found(Rect),
    Ambiguous(usize),
    NotFound,
}

fn strip_unread_prefix(lower: &str) -> &str {
    if let Some(tail) = lower.strip_prefix('(') {
        let digits = tail.bytes().take_while(|b| b.is_ascii_digit()).count();
        if (1..=6).contains(&digits) {
            let rest = &tail[digits..];
            let rest = rest.strip_prefix('+').unwrap_or(rest);
            if let Some(after_paren) = rest.strip_prefix(") ") {
                return after_paren.trim();
            }
        }
    }
    let digits_end = lower
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits_end == 0 {
        return lower;
    }
    let after_digits = &lower[digits_end..];
    if let Some(rest) = after_digits
        .strip_prefix(" unread messages ")
        .or_else(|| after_digits.strip_prefix(" unread message "))
    {
        rest.trim()
    } else {
        lower
    }
}

fn word_bounded_at(haystack: &str, pos: usize, len: usize) -> bool {
    let end = pos + len;
    if end > haystack.len() {
        return false;
    }
    let left_ok = haystack[..pos]
        .chars()
        .next_back()
        .is_none_or(|ch| !ch.is_alphanumeric());
    let right_ok = haystack[end..]
        .chars()
        .next()
        .is_none_or(|ch| !ch.is_alphanumeric());
    left_ok && right_ok
}

fn starts_with_word_bounded(haystack: &str, needle: &str) -> bool {
    haystack.starts_with(needle) && word_bounded_at(haystack, 0, needle.len())
}

fn contains_word_bounded(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let pos = start + rel;
        if word_bounded_at(haystack, pos, needle.len()) {
            return true;
        }
        start = pos + 1;
        while start < haystack.len() && !haystack.is_char_boundary(start) {
            start += 1;
        }
        if start >= haystack.len() {
            break;
        }
    }
    false
}

pub(super) fn match_point_targets<'a>(
    f: &'a Frame,
    name: &str,
    button: bool,
    link: bool,
) -> (Option<&'a Target>, PointMatch) {
    let (target, m, _) = match_point_targets_tiered(f, name, button, link);
    (target, m)
}

pub(super) fn match_point_targets_tiered<'a>(
    f: &'a Frame,
    name: &str,
    button: bool,
    link: bool,
) -> (Option<&'a Target>, PointMatch, Option<u8>) {
    let needle = name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return (None, PointMatch::NotFound, None);
    }
    // Tier 1: buttons/links.
    if f.controls_capped {
        let matches: Vec<&Target> = f
            .targets
            .iter()
            .filter(|t| {
                t.is_button_or_link()
                    && t.label.trim().to_ascii_lowercase() == needle
                    && (!button
                        || t.role.eq_ignore_ascii_case("button")
                        || t.role.eq_ignore_ascii_case("AXButton"))
                    && (!link
                        || t.role.eq_ignore_ascii_case("link")
                        || t.role.eq_ignore_ascii_case("AXLink"))
            })
            .collect();
        if matches.len() == 1 {
            return (
                Some(matches[0]),
                PointMatch::Found(matches[0].rect),
                Some(1),
            );
        }
        if matches.len() > 1 {
            return (None, PointMatch::Ambiguous(matches.len()), Some(1));
        }
        if button || link {
            return (None, PointMatch::NotFound, None);
        }
    } else {
        let step = Step {
            click: Some(if button {
                ClickBinding::NamedButton
            } else {
                ClickBinding::ExactLabel
            }),
            ..Step::new(format!("Click {name}"))
        };
        let candidates = step.click_candidates(f).unwrap_or_default();
        let matched: Vec<&Target> = candidates
            .into_iter()
            .filter(|t| {
                t.is_button_or_link()
                    && (!link
                        || t.role.eq_ignore_ascii_case("link")
                        || t.role.eq_ignore_ascii_case("AXLink"))
            })
            .collect();
        if matched.len() == 1 {
            return (
                Some(matched[0]),
                PointMatch::Found(matched[0].rect),
                Some(1),
            );
        }
        if matched.len() > 1 {
            return (None, PointMatch::Ambiguous(matched.len()), Some(1));
        }
        if button || link {
            return (None, PointMatch::NotFound, None);
        }
    }
    // Tier 2: exact single match on clickable ARIA row/item or browser tab targets.
    let row_matches: Vec<&Target> = f
        .targets
        .iter()
        .filter(|t| {
            matches!(t.role.as_str(), "row" | "item" | "tab")
                && t.label.trim().to_ascii_lowercase() == needle
        })
        .collect();
    if row_matches.len() == 1 {
        return (
            Some(row_matches[0]),
            PointMatch::Found(row_matches[0].rect),
            Some(2),
        );
    }
    if row_matches.len() > 1 {
        return (None, PointMatch::Ambiguous(row_matches.len()), Some(2));
    }
    if needle.len() >= 3 {
        let is_eligible =
            |t: &&Target| t.is_button_or_link() || matches!(t.role.as_str(), "row" | "item" | "tab");
        // Tier 3: word-bounded title-start match (after optional unread-count prefix).
        let start_matches: Vec<&Target> = f
            .targets
            .iter()
            .filter(|t| {
                if !is_eligible(t) {
                    return false;
                }
                let lbl = t.label.trim().to_ascii_lowercase();
                starts_with_word_bounded(strip_unread_prefix(&lbl), &needle)
            })
            .collect();
        if start_matches.len() == 1 {
            return (
                Some(start_matches[0]),
                PointMatch::Found(start_matches[0].rect),
                Some(3),
            );
        }
        if start_matches.len() > 1 {
            return (None, PointMatch::Ambiguous(start_matches.len()), Some(3));
        }
        // Tier 4: word-bounded match anywhere (only when Tier 3 had 0 matches).
        let word_matches: Vec<&Target> = f
            .targets
            .iter()
            .filter(|t| {
                if !is_eligible(t) {
                    return false;
                }
                let lbl = t.label.trim().to_ascii_lowercase();
                contains_word_bounded(&lbl, &needle)
            })
            .collect();
        if word_matches.len() == 1 {
            return (
                Some(word_matches[0]),
                PointMatch::Found(word_matches[0].rect),
                Some(4),
            );
        }
        if word_matches.len() > 1 {
            return (None, PointMatch::Ambiguous(word_matches.len()), Some(4));
        }
    }
    (None, PointMatch::NotFound, None)
}

#[cfg(test)]
pub(super) fn match_point_target<'a>(
    f: &'a Frame,
    name: &str,
    button: bool,
    link: bool,
) -> Option<&'a Target> {
    match_point_targets(f, name, button, link).0
}

pub(super) fn match_point_span(f: &Frame, name: &str) -> PointMatch {
    let needle = name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return PointMatch::NotFound;
    }
    let clean_span = |raw: &str| -> String {
        let t = raw.trim();
        t.strip_prefix("[tab] ").unwrap_or(t).trim().to_ascii_lowercase()
    };
    let exact: Vec<&Span> = f
        .spans
        .iter()
        .filter(|s| s.rect.valid() && clean_span(&s.text) == needle)
        .collect();
    if exact.len() == 1 {
        return PointMatch::Found(exact[0].rect);
    }
    if exact.len() > 1 {
        return PointMatch::Ambiguous(exact.len());
    }
    if needle.len() >= 3 {
        let start: Vec<&Span> = f
            .spans
            .iter()
            .filter(|s| {
                if !s.rect.valid() {
                    return false;
                }
                let lbl = clean_span(&s.text);
                starts_with_word_bounded(strip_unread_prefix(&lbl), &needle)
            })
            .collect();
        if start.len() == 1 {
            return PointMatch::Found(start[0].rect);
        }
        if start.len() > 1 {
            return PointMatch::Ambiguous(start.len());
        }
    }
    PointMatch::NotFound
}

pub(super) fn position(window: Rect, target: Rect) -> &'static str {
    let (x, y) = target.center();
    let column = ((x - window.x) * 3. / window.w.max(1.)) as usize;
    let row = ((y - window.y) * 3. / window.h.max(1.)) as usize;
    [
        ["top left", "top center", "top right"],
        ["middle left", "center", "middle right"],
        ["bottom left", "bottom center", "bottom right"],
    ][row.min(2)][column.min(2)]
}

impl Run<'_> {
    pub(super) async fn point(&mut self, c: &Session<'_>, label: &str) -> Result<Value> {
        ensure!(
            self.origin != Origin::Mcp,
            "Ask Hover directly to point to a control."
        );
        ensure!(
            self.mode != Mode::Background,
            "Choose a desktop mode to read the active window"
        );
        ensure!(
            c.p.screen,
            "Enable screen access in Connections > Desktop access > Read the active window, then save and ask again."
        );
        ensure!(
            label.len() <= 320 && !label.chars().any(char::is_control),
            "Name one visible button or link."
        );
        let lower = label.to_ascii_lowercase();
        let button = lower.ends_with(" button");
        let link = lower.ends_with(" link");
        let name = if button {
            &label[..label.len() - 7]
        } else if link {
            &label[..label.len() - 5]
        } else {
            label
        };
        self.engine.lock.hands_off(self.ticket);
        self.engine
            .event("desktop", json!({"req_id":self.id,"mode":self.mode}));
        self.log(
            "routing",
            &format!("Point to {label}"),
            "Guide pointer",
            None,
            None,
            None,
        )?;
        self.ready().await?;
        let observed = self.engine.observe(false).await;
        self.engine.device.release_capture();
        let f = observed?;
        ensure!(
            !f.restricted && !guard::private_frame(&f),
            "Protected window excluded"
        );
        ensure!(!f.browser_alert, "{}", READ_BROWSER_BLOCK);
        ensure!(guard::injection_region(&f).is_none(), "{}", READ_BLOCK);
        let incomplete = f.source.contains("(partial)") && !f.controls_capped;
        let excluded_list = guard::parse_excluded_apps(&c.p.excluded_apps);
        let fg_id = (f.window.pid, f.window.id);
        let mut frames: Vec<Frame> = Vec::new();
        let mut skips: Vec<String> = Vec::new();
        if incomplete {
            skips.push("fg:partial".into());
        } else if guard::window_matches_exclusions(&f.window, &excluded_list) {
            skips.push("fg:excluded".into());
        } else {
            frames.push(f);
        }
        let dev = self.engine.device.clone();
        match tokio::task::spawn_blocking(move || dev.displays(true))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("no displays")))
        {
            Ok(screens) => {
                for screen in screens {
                    if screen.windows.is_empty() {
                        skips.push(format!("d{}:empty", screen.id));
                        continue;
                    }
                    let observed_other = self.engine.observe_on(false, Some(screen.id)).await;
                    self.engine.device.release_capture();
                    let other = match observed_other {
                        Ok(o) => o,
                        Err(_) => {
                            skips.push(format!("d{}:obs_err", screen.id));
                            continue;
                        }
                    };
                    if (other.window.pid, other.window.id) == fg_id {
                        skips.push(format!("d{}:same_fg", screen.id));
                        continue;
                    }
                    if other.restricted {
                        skips.push(format!("d{}:restricted", screen.id));
                        continue;
                    }
                    if guard::private_frame(&other) {
                        skips.push(format!("d{}:private", screen.id));
                        continue;
                    }
                    if guard::window_matches_exclusions(&other.window, &excluded_list) {
                        skips.push(format!("d{}:excluded", screen.id));
                        continue;
                    }
                    if other.browser_alert {
                        skips.push(format!("d{}:browser_alert", screen.id));
                        continue;
                    }
                    if guard::injection_region(&other).is_some() {
                        skips.push(format!("d{}:injection", screen.id));
                        continue;
                    }
                    if other.source.contains("(partial)") && !other.controls_capped {
                        skips.push(format!("d{}:partial", screen.id));
                        continue;
                    }
                    frames.push(other);
                }
            }
            Err(_) => skips.push("displays:err".into()),
        }
        let mut found: Option<(&Frame, Rect)> = None;
        let mut ambiguous_count = 0usize;
        // Pass 1: interactive targets across all eligible windows, preferring
        // real buttons/tabs/row-titles (Tiers 1-3) on any monitor over weak
        // Tier 4 prose mentions inside a chat/editor window.
        let evaluated: Vec<(&Frame, PointMatch, Option<u8>)> = frames
            .iter()
            .map(|frame| {
                let (_, m, tier) = match_point_targets_tiered(frame, name, button, link);
                (frame, m, tier)
            })
            .collect();
        for tier in 1u8..=4u8 {
            let mut tier_found: Vec<(&Frame, Rect)> = Vec::new();
            let mut tier_ambig = 0usize;
            for &(frame, m, t) in &evaluated {
                if t == Some(tier) {
                    match m {
                        PointMatch::Found(rect) => tier_found.push((frame, rect)),
                        PointMatch::Ambiguous(n) => tier_ambig += n,
                        PointMatch::NotFound => {}
                    }
                }
            }
            if !tier_found.is_empty() || tier_ambig > 0 {
                if tier_ambig == 0
                    && (tier_found.len() == 1
                        || (tier <= 3
                            && frames
                                .first()
                                .is_some_and(|fg| std::ptr::eq(fg, tier_found[0].0))))
                {
                    found = Some(tier_found[0]);
                } else {
                    ambiguous_count += tier_ambig + tier_found.len();
                }
                break;
            }
        }
        // Pass 2: read-only static text Span fallback when no target matched.
        if found.is_none() && !button && !link {
            for frame in &frames {
                match match_point_span(frame, name) {
                    PointMatch::Found(rect) => {
                        found = Some((frame, rect));
                        break;
                    }
                    PointMatch::Ambiguous(n) => ambiguous_count += n,
                    PointMatch::NotFound => {}
                }
            }
        }
        let Some((target_frame, target_rect)) = found else {
            let skip_note = if skips.is_empty() {
                String::new()
            } else {
                format!(" [{}]", skips.join(","))
            };
            let reason = if ambiguous_count > 0 {
                format!(
                    "Ambiguous ({ambiguous_count} matches) across {} window(s){skip_note}",
                    frames.len()
                )
            } else {
                format!("0 matches across {} window(s){skip_note}", frames.len())
            };
            let _ = self.log(
                "stopped",
                &format!("Could not locate {label}"),
                &reason,
                None,
                None,
                None,
            );
            if ambiguous_count > 1 {
                bail!("Multiple visible controls matched that label. Be slightly more specific or name the app/display. No input sent.");
            }
            bail!("I couldn’t find one visible button or link with that exact label. No input sent.");
        };
        ensure!(self.engine.lock.live(self.ticket), "Stopped");
        let area = position(target_frame.window.bounds, target_rect);
        let app_label = guard::safe_app_name(&target_frame.window, &c.k.redactor);
        let where_label = if app_label.is_empty() {
            "the active window".to_owned()
        } else {
            app_label
        };
        self.step = 1;
        let answer = format!("Look at the {area} of {where_label}. No input sent.");
        self.log(
            "point",
            "Located one control",
            area,
            None,
            None,
            Some(target_rect),
        )?;
        Ok(json!({"answer":answer, "located":true}))
    }
}

#[cfg(test)]
mod point_tests {
    use super::*;

    #[test]
    fn parses_point_and_guide_requests_and_strips_trailing_context() {
        assert_eq!(parse_point("point to Facebook"), Some("Facebook"));
        assert_eq!(parse_point("guide me to Facebook"), Some("Facebook"));
        assert_eq!(
            parse_point("point to Facebook on WhatsApp Web"),
            Some("Facebook")
        );
        assert_eq!(
            parse_point("Point to Send on the left monitor"),
            Some("Send")
        );
        assert_eq!(parse_point("Can you point to Facebook?"), Some("Facebook"));
        assert_eq!(
            parse_point("On the left screen, point to Facebook"),
            Some("Facebook")
        );
        assert_eq!(
            parse_point("In WhatsApp Web, guide me to the Facebook thread"),
            Some("Facebook")
        );
        assert_eq!(
            parse_point("Point to the Facebook chat in WhatsApp"),
            Some("Facebook")
        );
        assert_eq!(
            parse_point("Point to WhatsApp first"),
            Some("WhatsApp")
        );
        assert_eq!(
            parse_point("Point to Kind Patches please"),
            Some("Kind Patches")
        );

        let mut frame = Frame::default();
        frame.targets.push(Target {
            role: "row".into(),
            label: "3 unread messages Facebook Thursday".into(),
            rect: Rect {
                x: -1754.,
                y: 978.,
                w: 443.,
                h: 28.,
            },
            ..Default::default()
        });
        assert!(match_point_target(&frame, "Facebook", false, false).is_some());
        frame.targets.push(Target {
            role: "row".into(),
            label: "Facebook Marketplace".into(),
            rect: Rect {
                x: -1754.,
                y: 1020.,
                w: 443.,
                h: 28.,
            },
            ..Default::default()
        });
        assert!(match_point_target(&frame, "Facebook", false, false).is_none());

        // Kind Patches uniquely matches its title-start row even when a message
        // preview target also contains "Kind Patches".
        let mut wa_frame = Frame::default();
        let title_rect = Rect {
            x: -1754.,
            y: 1050.,
            w: 443.,
            h: 28.,
        };
        wa_frame.targets.push(Target {
            role: "row".into(),
            label: "Kind Patches Wednesday".into(),
            rect: title_rect,
            ..Default::default()
        });
        wa_frame.targets.push(Target {
            role: "item".into(),
            label: "Get the most out of your Kind Patches. Consistency is key.".into(),
            rect: Rect {
                x: -1754.,
                y: 1080.,
                w: 443.,
                h: 22.,
            },
            ..Default::default()
        });
        assert_eq!(
            match_point_targets(&wa_frame, "Kind Patches", false, false).1,
            PointMatch::Found(title_rect)
        );

        // Facebook uniquely matches its chat row even when the chat header
        // button "Contact info Facebook" is also visible in the same window.
        let mut fb_frame = Frame::default();
        let fb_rect = Rect {
            x: -2773.,
            y: 1446.,
            w: 848.,
            h: 120.,
        };
        fb_frame.targets.push(Target {
            role: "row".into(),
            label: "Facebook Thursday".into(),
            rect: fb_rect,
            ..Default::default()
        });
        fb_frame.targets.push(Target {
            role: "button".into(),
            label: "Contact info Facebook".into(),
            rect: Rect {
                x: -1911.,
                y: 1025.,
                w: 1716.,
                h: 107.,
            },
            ..Default::default()
        });
        assert_eq!(
            match_point_targets(&fb_frame, "Facebook", false, false).1,
            PointMatch::Found(fb_rect)
        );

        // Static text Span fallback finds a unique exact span and rejects duplicates.
        let mut span_frame = Frame::default();
        let span_rect = Rect {
            x: 100.,
            y: 200.,
            w: 140.,
            h: 24.,
        };
        span_frame.spans.push(Span {
            text: "Kind Patches".into(),
            rect: span_rect,
        });
        assert_eq!(
            match_point_span(&span_frame, "Kind Patches"),
            PointMatch::Found(span_rect)
        );
        span_frame.spans.push(Span {
            text: "kind patches".into(),
            rect: Rect {
                x: 100.,
                y: 300.,
                w: 140.,
                h: 24.,
            },
        });
        assert_eq!(
            match_point_span(&span_frame, "Kind Patches"),
            PointMatch::Ambiguous(2)
        );

        // Browser tab with unread count "(1) WhatsApp" matches "WhatsApp".
        let mut tab_frame = Frame::default();
        let tab_rect = Rect {
            x: -1800.,
            y: 550.,
            w: 180.,
            h: 34.,
        };
        tab_frame.targets.push(Target {
            role: "tab".into(),
            label: "(1) WhatsApp".into(),
            rect: tab_rect,
            ..Default::default()
        });
        assert_eq!(
            match_point_targets(&tab_frame, "WhatsApp", false, false).1,
            PointMatch::Found(tab_rect)
        );
        assert_eq!(
            match_point_targets_tiered(&tab_frame, "WhatsApp", false, false).2,
            Some(3)
        );

        // Chat/prose substring mention classifies as Tier 4 so a Tier 1-3 control
        // on another monitor takes precedence over the chat window.
        let mut chat_frame = Frame::default();
        chat_frame.targets.push(Target {
            role: "item".into(),
            label: "Try 2.3: Click Kind Patches in WhatsApp Web".into(),
            rect: Rect {
                x: 200.,
                y: 400.,
                w: 600.,
                h: 32.,
            },
            ..Default::default()
        });
        assert_eq!(
            match_point_targets_tiered(&chat_frame, "Kind Patches", false, false).2,
            Some(4)
        );
    }
}

pub(super) fn parse_ask(goal: &str) -> Option<(&str, bool)> {
    static ASK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?is)^ask\s+(?:(?P<pair>(?:both\s+)?(?:claude(?:\s+code)?\s+(?:and|&)\s+codex|",
            r"codex\s+(?:and|&)\s+claude(?:\s+code)?))|claude(?:\s+code)?)",
            r"(?:\s*[:,]\s*|\s+(?:to\s+)?|$)(?P<question>.*)$"
        ))
        .unwrap()
    });

    let caps = ASK.captures(crate::utterance::lead(goal))?;
    Some((
        caps.name("question")?.as_str().trim(),
        caps.name("pair").is_some(),
    ))
}

async fn reply(c: &Session<'_>, vessel: Vessel, question: &str) -> Result<String> {
    let prefs = Prefs {
        vessel,
        ..c.p.clone()
    };
    let prompt = format!("A user asks through Hover. Answer the following question in text only. You have no screen, files or tools.\n\n{question}");
    let purpose = if vessel == Vessel::Claude {
        "ask_claude"
    } else {
        "ask_codex"
    };
    let answer = crate::trace::labelled(
        purpose,
        providers::generate(c.http, c.k, &prefs, &prompt, None, false),
    )
    .await?;
    ensure!(
        !guard::injected(&answer),
        "Reply withheld by a local safety check"
    );
    Ok(answer)
}

impl Run<'_> {
    pub(super) async fn ask(
        &mut self,
        c: &Session<'_>,
        question: &str,
        both: bool,
    ) -> Result<Value> {
        ensure!(
            self.origin != Origin::Mcp,
            "Ask Hover directly to contact a model by name."
        );
        ensure!(
            !question.is_empty(),
            "Include a question after the model name."
        );
        ensure!(
            self.mode != Mode::Background,
            "Choose Safety or YOLO to ask a model by name."
        );
        let names = if both { "Claude and Codex" } else { "Claude" };
        let label = format!("Ask {names}");
        if !self.mode.drives_desktop() {
            return Ok(
                json!({"proposed":label,"message":format!("{label}. No question sent."),"needs_drive":self.mode==Mode::DryRun}),
            );
        }
        c.p.require_network()?;
        ensure!(
            !c.k.redactor.secret(question),
            "Remove sensitive values from the task"
        );
        ensure!(
            !question
                .chars()
                .any(|ch| (ch.is_control() && !matches!(ch, '\n' | '\t'))
                    || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
            "Remove hidden control characters from the question."
        );
        // Local review is mandatory even for voice and YOLO. No running
        // conversations, file access, web search or shared provider history.
        self.review(Review {
            nonce: Uuid::new_v4().to_string(),
            req_id: self.id.clone(),
            label,
            context: "Text only · One question".into(),
            reason: if self.origin == Origin::Voice {
                "Text only. Short replies also go to the voice service."
            } else {
                "Only this question will be sent. No screen, files or tools."
            }
            .into(),
            details: question.into(),
            probability: 1.,
            rect: Rect::default(),
            expires: review_expiry(),
        })
        .await?;
        self.check_drive_mode()?;
        self.engine.preferences().require_network()?;
        self.engine.lock.hands_off(self.ticket);
        self.via = format!("{names} · CLI");
        self.log(
            "working",
            &format!("Waiting for {names}"),
            "Text only",
            None,
            None,
            None,
        )?;
        self.ready().await?;
        // Both futures stay in this run. Stop drops them and their CLI children.
        let claude = reply(c, Vessel::Claude, question);
        let (answer, summary, complete) = if both {
            let (a, b) = tokio::join!(claude, reply(c, Vessel::Codex, question));
            ensure!(
                a.is_ok() || b.is_ok(),
                "Neither model answered. Check Claude and Codex in Connections."
            );
            let complete = a.is_ok() && b.is_ok();
            let section = |name: &str, result: Result<String>| match result {
                Ok(text) => format!("**{name}**\n\n{text}"),
                Err(_) => format!("**{name}**\n\nNo usable reply. Check {name} in Connections."),
            };
            let a = section("Claude", a);
            let b = section("Codex", b);
            (
                format!("{a}\n\n{b}"),
                format!("{}\n\n{}", short(&a, 900), short(&b, 900)),
                complete,
            )
        } else {
            let text = claude
                .await
                .context("Claude did not return a usable reply. Check Claude in Connections.")?;
            let summary = short(&text, 1800);
            (text, summary, true)
        };
        self.log(
            "complete",
            if !both {
                "Claude answered"
            } else if complete {
                "Both models answered"
            } else {
                "One of two models answered"
            },
            names,
            None,
            None,
            None,
        )?;
        let mut result = json!({"answer":answer, "model_reply":true});
        if self.origin == Origin::Voice {
            result["speech_summary"] = json!(summary);
        }
        Ok(result)
    }
}
