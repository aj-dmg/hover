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
    let lower_label = label.to_ascii_lowercase();
    let mut trimmed = label;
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
    let lower_trimmed = trimmed.to_ascii_lowercase();
    for noun in [
        " conversation",
        " message",
        " thread",
        " chat",
        " row",
        " item",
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
    (!trimmed.is_empty()).then_some(trimmed)
}

pub(super) fn match_point_target<'a>(
    f: &'a Frame,
    name: &str,
    button: bool,
    link: bool,
) -> Option<&'a Target> {
    let needle = name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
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
            return Some(matches[0]);
        }
        if !matches.is_empty() || button || link {
            return None;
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
        let direct = candidates.first().copied().filter(|t| {
            candidates.len() == 1
                && t.is_button_or_link()
                && (!link
                    || t.role.eq_ignore_ascii_case("link")
                    || t.role.eq_ignore_ascii_case("AXLink"))
        });
        if direct.is_some() || button || link {
            return direct;
        }
    }
    // Fall back to exact single match on clickable ARIA row/item targets (e.g., WhatsApp rows).
    let row_matches: Vec<&Target> = f
        .targets
        .iter()
        .filter(|t| {
            matches!(t.role.as_str(), "row" | "item")
                && t.label.trim().to_ascii_lowercase() == needle
        })
        .collect();
    if row_matches.len() == 1 {
        return Some(row_matches[0]);
    }
    // Finally, allow a unique word-bounded match for labels >= 3 chars
    // (covers both prefixes like "Facebook Marketplace" and unread rows like
    // "3 unread messages Facebook Thursday" without letting a prefix beat ambiguity).
    if needle.len() >= 3 {
        let word_matches: Vec<&Target> = f
            .targets
            .iter()
            .filter(|t| {
                if !(t.is_button_or_link() || matches!(t.role.as_str(), "row" | "item")) {
                    return false;
                }
                let lbl = t.label.trim().to_ascii_lowercase();
                let mut start = 0;
                while let Some(rel) = lbl[start..].find(&needle) {
                    let pos = start + rel;
                    let end = pos + needle.len();
                    let left_ok = lbl[..pos]
                        .chars()
                        .next_back()
                        .is_none_or(|ch| !ch.is_alphanumeric());
                    let right_ok = lbl[end..]
                        .chars()
                        .next()
                        .is_none_or(|ch| !ch.is_alphanumeric());
                    if left_ok && right_ok {
                        return true;
                    }
                    start = pos + 1;
                    if start >= lbl.len() {
                        break;
                    }
                }
                false
            })
            .collect();
        if word_matches.len() == 1 {
            return Some(word_matches[0]);
        }
    }
    None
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
        let mut found: Option<(Frame, Rect)> = if !incomplete {
            match_point_target(&f, name, button, link).map(|t| {
                let r = t.rect;
                (f.clone(), r)
            })
        } else {
            None
        };
        if found.is_none() {
            let fg_id = (f.window.pid, f.window.id);
            let dev = self.engine.device.clone();
            if let Ok(screens) = tokio::task::spawn_blocking(move || dev.displays(true)).await.unwrap_or(Err(anyhow::anyhow!("no displays"))) {
                for screen in screens {
                    let observed_other = self.engine.observe_on(false, Some(screen.id)).await;
                    self.engine.device.release_capture();
                    let Ok(other) = observed_other else {
                        continue;
                    };
                    if (other.window.pid, other.window.id) == fg_id
                        || other.restricted
                        || guard::private_frame(&other)
                        || other.browser_alert
                        || guard::injection_region(&other).is_some()
                        || (other.source.contains("(partial)") && !other.controls_capped)
                    {
                        continue;
                    }
                    if let Some(t) = match_point_target(&other, name, button, link) {
                        let r = t.rect;
                        found = Some((other, r));
                        break;
                    }
                }
            }
        }
        let Some((target_frame, target_rect)) = found else {
            let _ = self.log(
                "stopped",
                &format!("Could not locate {label}"),
                "Guide pointer",
                None,
                None,
                None,
            );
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
