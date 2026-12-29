//! The Windows adapter only compiles on Windows. Its decisions are plain
//! functions, checked here on every platform.
use reflexdesk::model;

#[path = "../src/platform/windows/rules.rs"]
#[allow(dead_code)]
mod rules;

use model::Rect;
use rules::*;
use std::time::Duration;

fn app(class: &str) -> Surface<'_> {
    Surface {
        visible: true,
        class,
        width: 1200.,
        height: 800.,
        ..Default::default()
    }
}
/// The window picked from a stacking order, as the adapter walks it.
fn front(windows: &[Surface]) -> Option<usize> {
    let mut spare = None;
    for (i, w) in windows.iter().enumerate() {
        match choose(w, i == 0) {
            Choice::Take => return Some(i),
            Choice::Spare => spare = spare.or(Some(i)),
            Choice::Skip => {}
        }
    }
    spare
}

#[test]
fn the_taskbar_is_never_the_app_behind_hover_at_any_scale() {
    let hover = Surface {
        own: true,
        topmost: true,
        ..app("Tauri Window")
    };
    // 48 pixels tall at 100 percent, 72 at 150 and 96 at 200.
    for height in [48., 60., 72., 96.] {
        let taskbar = Surface {
            topmost: true,
            width: 2880.,
            height,
            ..app("Shell_TrayWnd")
        };
        assert_eq!(front(&[hover, taskbar, app("Notepad")]), Some(2));
        assert_eq!(front(&[taskbar, app("Notepad")]), Some(1));
    }
    assert_eq!(front(&[hover, app("Progman")]), None);
}

#[test]
fn windows_nobody_can_use_are_not_the_app_behind_hover() {
    let hover = Surface {
        own: true,
        ..app("Tauri Window")
    };
    let suspended = Surface {
        cloaked: true,
        ..app("ApplicationFrameWindow")
    };
    let overlay = Surface {
        click_through: true,
        topmost: true,
        ..app("CEF-OSC-WIDGET")
    };
    let palette = Surface {
        helper: true,
        ..app("Palette")
    };
    assert_eq!(
        front(&[hover, overlay, suspended, palette, app("Notepad")]),
        Some(4)
    );
    // The window that has focus is used even if it is a tool window.
    assert_eq!(front(&[palette, app("Notepad")]), Some(0));
}

#[test]
fn an_always_on_top_window_is_used_only_with_focus_or_alone() {
    let hover = Surface {
        own: true,
        ..app("Tauri Window")
    };
    let pinned = Surface {
        topmost: true,
        ..app("Video")
    };
    assert_eq!(front(&[hover, pinned, app("Notepad")]), Some(2));
    assert_eq!(front(&[pinned, app("Notepad")]), Some(0));
    assert_eq!(front(&[hover, pinned]), Some(1));
}

#[test]
fn waiting_for_a_focus_switch_ends_on_success_or_time() {
    let step = Duration::from_millis(1);
    let mut left = 3;
    let found = poll(Duration::from_secs(5), step, || {
        left -= 1;
        (left == 0).then_some("target")
    });
    assert_eq!(found, Some("target"));
    assert_eq!(poll(Duration::from_millis(5), step, || None::<()>), None);
    assert_eq!(poll(Duration::ZERO, step, || Some(1)), Some(1));
}

#[test]
fn a_control_that_vanishes_mid_scan_is_read_again_once() {
    let mut runs = 0;
    let read = reread(
        |e| *e == "gone",
        || {
            runs += 1;
            if runs == 1 {
                Err("gone")
            } else {
                Ok("frame")
            }
        },
    );
    assert_eq!((read, runs), (Ok("frame"), 2));
    for (error, expected) in [("gone", 2), ("denied", 1)] {
        let mut runs = 0;
        let read: Result<(), _> = reread(
            |e| *e == "gone",
            || {
                runs += 1;
                Err(error)
            },
        );
        assert_eq!((read, runs), (Err(error), expected));
    }
}

#[test]
fn a_control_on_the_screen_is_read_on_a_long_scrolled_page() {
    // 3000 rows above the view, then the one button the user sees.
    let mut offscreen = vec![true; 3000];
    offscreen.push(false);
    let (order, partial) = reading_order(&offscreen, 2000);
    assert_eq!((order[0], order.len(), partial), (3000, 3001, false));
    assert_eq!(&order[1..4], [0, 1, 2]);
    // A short window keeps tree order for what is visible.
    assert_eq!(
        reading_order(&[false, true, false], 2000),
        (vec![0, 2, 1], false)
    );
    assert!(!reading_order(&vec![false; 2000], 2000).1);
    assert!(reading_order(&vec![false; 2001], 2000).1);
}

#[test]
fn a_menu_item_is_clicked_only_when_it_is_the_chosen_control() {
    let r = Rect {
        x: 40.,
        y: 60.,
        w: 180.,
        h: 24.,
    };
    assert!(same_control("Save", r, "Save ", Rect { x: 41., ..r }));
    assert!(same_control("Text field", r, "", r));
    // A dialog button over the chosen control.
    assert!(!same_control("Save", r, "Delete", r));
    assert!(!same_control("Save", r, "", r));
    assert!(!same_control("Save", r, "Save", Rect { y: 90., ..r }));
    assert!(!same_control(
        "Save",
        Rect::default(),
        "Save",
        Rect::default()
    ));
}

#[test]
fn a_swapped_mouse_still_clicks() {
    assert_eq!(primary_button(false), (2, 4));
    assert_eq!(primary_button(true), (8, 16));
}

#[test]
fn store_app_frames_are_recognized() {
    assert!(hosts_store_apps("ApplicationFrameHost.exe"));
    assert!(!hosts_store_apps("Notepad.exe"));
}

#[test]
fn the_first_read_of_a_chromium_page_waits_for_its_content() {
    let page = Rect {
        x: 0.,
        y: 100.,
        w: 1200.,
        h: 700.,
    };
    let toolbar = Rect {
        y: 10.,
        w: 40.,
        h: 40.,
        ..page
    };
    let link = Rect { y: 300., ..toolbar };
    let pending =
        |class, doc, controls: &[Rect]| page_pending(class, doc, controls.iter().copied());
    assert!(pending("Chrome_WidgetWin_1", None, &[toolbar]));
    assert!(pending("Chrome_WidgetWin_1", Some(page), &[toolbar]));
    assert!(!pending("Chrome_WidgetWin_1", Some(page), &[toolbar, link]));
    assert!(!pending("Notepad", None, &[]));
}

#[test]
fn a_large_picture_fits_the_text_reader() {
    assert_eq!(shrink(1920, 1080, 2600), 1.);
    assert_eq!(shrink(5200, 1000, 2600), 0.5);
    assert_eq!(shrink(1000, 5200, 2600), 0.5);
    assert_eq!(shrink(10, 10, 0), 1.);
}

#[test]
fn a_recognized_app_is_found_by_its_start_menu_name() {
    let menu = tempfile::tempdir().unwrap();
    let nested = menu.path().join("Discord Inc");
    std::fs::create_dir(&nested).unwrap();
    for file in ["Slack.lnk", "Slack Helper.lnk", "Cursor.txt"] {
        std::fs::write(menu.path().join(file), "").unwrap();
    }
    std::fs::write(nested.join("Discord.lnk"), "").unwrap();
    std::fs::write(menu.path().join("Visual Studio Code.lnk"), "").unwrap();
    let roots = [menu.path().join("missing"), menu.path().to_owned()];
    let found = |exe| shortcut(&roots, exe).map(|p| p.file_name().unwrap().to_owned());
    assert_eq!(found("slack.exe").unwrap(), "Slack.lnk");
    assert_eq!(found("discord.exe").unwrap(), "Discord.lnk");
    assert_eq!(found("code.exe").unwrap(), "Visual Studio Code.lnk");
    assert!(found("cursor.exe").is_none());
    assert_eq!(programs("teams.exe"), ["ms-teams.exe", "teams.exe"]);
    assert_eq!(programs("slack.exe"), ["slack.exe"]);
}

#[test]
fn only_a_writable_notepad_document_in_the_same_process_qualifies() {
    let class = "RichEditD2DPT";
    let allowed = notepad_editor;
    assert!(allowed("Notepad.exe", 27, 27, class, Some(false)));
    for app in ["chrome.exe", "msedge.exe", "word.exe", "Notepad.exe.fake"] {
        assert!(!allowed(app, 27, 27, class, Some(false)));
    }
    for flag in [None, Some(true)] {
        assert!(!allowed("Notepad.exe", 27, 27, class, flag));
    }
    assert!(!allowed("Notepad.exe", 27, 28, class, Some(false)));
    assert!(!allowed("Notepad.exe", 0, 0, class, Some(false)));
    assert!(!allowed("Notepad.exe", 27, 27, "Edit", Some(false)));
}

#[test]
fn a_notepad_document_must_start_blank_and_still_match_what_was_typed() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert!(matches_typed_prefix(&[], "hello", 0));
    assert!(!matches_typed_prefix(&units(" "), "hello", 0));
    assert!(!matches_typed_prefix(&units("draft"), "hello", 0));
    assert!(matches_typed_prefix(&units("hel"), "hello", 3));
    assert!(!matches_typed_prefix(&units("hey"), "hello", 3));
    assert!(!matches_typed_prefix(&units("he"), "hello", 3));
    assert!(matches_typed_prefix(&units("👋"), "👋 hi", 2));
}

#[test]
fn notepad_delta_supports_blank_and_non_blank_edits_and_rejects_drift() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    // Blank start behaves like prefix matching.
    assert_eq!(
        matches_typed_delta(&[], &[], "hello", 0, None),
        Some(DeltaMatch::Unchanged)
    );
    assert_eq!(
        matches_typed_delta(&[], &units("hel"), "hello", 3, None),
        Some(DeltaMatch::At(0))
    );
    assert_eq!(
        matches_typed_delta(&[], &units("hey"), "hello", 3, Some(0)),
        None
    );

    // Non-blank append at end (including CRLF existing lines and emoji).
    let existing = units("Line 1\r\n");
    assert_eq!(
        matches_typed_delta(&existing, &existing, "world 👋", 0, None),
        Some(DeltaMatch::Unchanged)
    );
    let after = units("Line 1\r\nworld ");
    let locked = matches_typed_delta(&existing, &after, "world 👋", 6, None);
    assert_eq!(locked, Some(DeltaMatch::At(existing.len())));
    let after_emoji = units("Line 1\r\nworld 👋");
    assert_eq!(
        matches_typed_delta(&existing, &after_emoji, "world 👋", 8, Some(existing.len())),
        Some(DeltaMatch::At(existing.len()))
    );

    // Mid-document insertion locks its caret offset and rejects external edits.
    let doc = units("Hello world");
    let inserted = units("Hello brave world");
    assert_eq!(
        matches_typed_delta(&doc, &inserted, "brave ", 6, None),
        Some(DeltaMatch::At(6))
    );
    // Once locked at offset 6, a shift to offset 0 must fail.
    let shifted = units("brave Hello world");
    assert_eq!(
        matches_typed_delta(&doc, &shifted, "brave ", 6, Some(6)),
        None
    );
    // An external modification to existing text fails even with matching length.
    let corrupted = units("Jello brave world");
    assert_eq!(
        matches_typed_delta(&doc, &corrupted, "brave ", 6, Some(6)),
        None
    );
}

#[test]
fn writable_document_requires_same_process_writable_and_focusable() {
    assert!(writable_document(42, 42, Some(false), true));
    assert!(!writable_document(42, 42, Some(true), true));
    assert!(!writable_document(42, 42, None, true));
    assert!(!writable_document(42, 42, Some(false), false));
    assert!(!writable_document(42, 43, Some(false), true));
    assert!(!writable_document(0, 0, Some(false), true));
}

#[test]
fn focus_retry_and_launch_visibility_respect_foreground_ownership() {
    assert!(retry_focus_on_foreground(false, true, false));
    assert!(retry_focus_on_foreground(false, false, true));
    assert!(!retry_focus_on_foreground(true, false, false));
    // A different external user app took focus: stop immediately.
    assert!(!retry_focus_on_foreground(false, false, false));

    assert!(launch_candidate_visible(true, false, false));
    assert!(launch_candidate_visible(false, true, false));
    assert!(!launch_candidate_visible(false, true, true));
    assert!(!launch_candidate_visible(false, false, false));
    assert_eq!(launch_window_id(0x0012_3456), 0x0012_3456);
    assert_eq!(launch_window_id(u64::MAX), 0);
}

#[test]
fn keyboard_gestures_skip_pointer_hit_and_scroll_deltas_are_calibrated() {
    use model::Gesture;
    assert!(!needs_pointer(&Gesture::Enter));
    assert!(!needs_pointer(&Gesture::Shortcut {
        key: "reload".into()
    }));
    assert!(needs_pointer(&Gesture::Click));
    assert!(needs_pointer(&Gesture::Double));
    assert!(needs_pointer(&Gesture::Scroll { lines: -6 }));
    assert!(needs_pointer(&Gesture::Type {
        text: "hi".into(),
        submit: false
    }));

    assert_eq!(scroll_wheel_delta(0), 0);
    assert_eq!(scroll_wheel_delta(-2), -120);
    assert_eq!(scroll_wheel_delta(2), 120);
    assert_eq!(scroll_wheel_delta(-6), -360);
    assert_eq!(scroll_wheel_delta(6), 360);
    assert_eq!(scroll_wheel_delta(-12), -720);
    assert_eq!(scroll_wheel_delta(12), 720);
}

#[test]
fn halves_cover_work_area_on_either_side_of_the_primary_display() {
    for (x, y, w, h) in [
        (0., 40., 1920., 1040.),
        (-2553., -200., 2505., 1440.),
        (1920., -1080., 1920., 1011.),
        (0., 0., 3840., 2080.),
    ] {
        let work = Rect { x, y, w, h };
        let a = tile_half(work, "left").unwrap();
        let b = tile_half(work, "right").unwrap();
        assert_eq!(a.x, work.x);
        assert_eq!(a.x + a.w, b.x);
        assert_eq!(b.x + b.w, work.x + work.w);
        assert_eq!((a.y, a.h, b.y, b.h), (y, h, y, h));
        assert_eq!(a.w, (w / 2.).floor());
        assert!(tile_half(work, "move_display").is_none());
        assert!(!tile_matches(a, b));
    }
    assert!(tile_half(Rect::default(), "left").is_none());
}

#[test]
fn window_tiles_compensate_for_invisible_borders_and_reject_clamped_results() {
    let half = Rect {
        x: -960.,
        y: 40.,
        w: 960.,
        h: 1040.,
    };
    for (left, top, right, bottom) in [
        (0., 0., 0., 0.),
        (7., 0., 7., 7.),
        (11., 1., 10., 11.),
        (16., 0., 16., 16.),
    ] {
        let outer = Rect {
            x: 80.,
            y: 90.,
            w: 800.,
            h: 600.,
        };
        let visible = Rect {
            x: 80. + left,
            y: 90. + top,
            w: 800. - left - right,
            h: 600. - top - bottom,
        };
        let pos = tile_outer(half, visible, outer).unwrap();
        assert_eq!(
            (
                pos.x + left,
                pos.y + top,
                pos.w - left - right,
                pos.h - top - bottom
            ),
            (half.x, half.y, half.w, half.h)
        );
    }
    assert!(tile_matches(
        Rect {
            x: half.x + 1.,
            ..half
        },
        half
    ));
    assert!(!tile_matches(Rect { w: 1200., ..half }, half));
    assert!(!tile_matches(Rect { y: 0., ..half }, half));
    assert!(tile_outer(half, half, Rect { x: 0., ..half }).is_none());
}

#[test]
fn password_restriction_only_triggers_for_visible_or_unreadable_edit_controls() {
    assert!(password_restricts_window(Some(true), true, false, true));
    assert!(password_restricts_window(Some(true), false, false, true));
    assert!(!password_restricts_window(Some(true), true, true, true));
    assert!(!password_restricts_window(Some(true), true, false, false));
    assert!(!password_restricts_window(Some(false), true, false, true));
    assert!(password_restricts_window(None, true, false, true));
    assert!(!password_restricts_window(None, false, false, true));
    assert!(!password_restricts_window(None, true, true, true));
    assert!(!password_restricts_window(None, true, false, false));
}

#[test]
fn start_menu_indexer_finds_safe_apps_and_blocks_system_tools() {
    let menu = tempfile::tempdir().unwrap();
    let nested = menu.path().join("OpenWhispr");
    std::fs::create_dir(&nested).unwrap();
    for file in [
        "Blender.lnk",
        "Steam.lnk",
        "Command Prompt.lnk",
        "Windows PowerShell.lnk",
        "Registry Editor.lnk",
        "cmd.lnk",
        "Uninstall OpenWhispr.lnk",
        "Remove Blender.lnk",
        "Steam Website.lnk",
        "Blender Readme.lnk",
        "Run.lnk",
    ] {
        std::fs::write(menu.path().join(file), "").unwrap();
    }
    std::fs::write(nested.join("OpenWhispr.lnk"), "").unwrap();

    let index = index_start_menu_shortcuts(&[menu.path().to_owned()]);
    assert_eq!(
        lookup_start_menu_shortcut(&index, "OpenWhispr").map(|(n, _)| n),
        Some("OpenWhispr".into())
    );
    assert_eq!(
        lookup_start_menu_shortcut(&index, "open whispr").map(|(n, _)| n),
        Some("OpenWhispr".into())
    );
    assert_eq!(
        lookup_start_menu_shortcut(&index, "blender").map(|(n, _)| n),
        Some("Blender".into())
    );
    assert_eq!(
        lookup_start_menu_shortcut(&index, "steam.exe").map(|(n, _)| n),
        Some("Steam".into())
    );

    for blocked in [
        "Command Prompt",
        "Windows PowerShell",
        "Registry Editor",
        "cmd",
        "Uninstall OpenWhispr",
        "Remove Blender",
        "Steam Website",
        "Blender Readme",
        "Run",
        "../Blender",
        "C:\\Windows\\notepad.exe",
    ] {
        assert!(
            lookup_start_menu_shortcut(&index, blocked).is_none(),
            "should block {blocked}"
        );
    }
}

#[test]
fn center_and_move_display_rects_fit_within_target_work_area() {
    let work = Rect {
        x: -1920.,
        y: 0.,
        w: 1920.,
        h: 1040.,
    };
    let small = Rect {
        x: 100.,
        y: 100.,
        w: 800.,
        h: 600.,
    };
    assert_eq!(
        center_rect(work, small),
        Some(Rect {
            x: -1360.,
            y: 220.,
            w: 800.,
            h: 600.,
        })
    );
    let oversized = Rect {
        x: 0.,
        y: 0.,
        w: 2560.,
        h: 1440.,
    };
    assert_eq!(move_to_display_rect(work, oversized), Some(work));
    assert!(center_rect(Rect::default(), small).is_none());
}

#[test]
fn pointer_hook_ignores_button_releases_and_scales_hidpi_deltas() {
    assert_eq!(pointer_hook_action(0x0200), PointerHookAction::Move);
    for down in [0x0201, 0x0204, 0x0207, 0x020B, 0x020A, 0x020E] {
        assert_eq!(pointer_hook_action(down), PointerHookAction::Takeover);
    }
    for up in [0x0202, 0x0205, 0x0208, 0x020C] {
        assert_eq!(pointer_hook_action(up), PointerHookAction::Ignore);
    }

    assert_eq!(scale_pointer_delta(6, -3, 96), (6.0, -3.0));
    assert_eq!(scale_pointer_delta(6, -3, 192), (3.0, -1.5));
    let (dx, dy) = scale_pointer_delta(9, 6, 144);
    assert!((dx - 6.0).abs() < 1e-6 && (dy - 4.0).abs() < 1e-6);
}

#[test]
fn unnamed_row_targets_inherit_child_text_spans_and_drop_empty_wrappers() {
    let row_rect = Rect {
        x: 10.,
        y: 100.,
        w: 320.,
        h: 64.,
    };
    let empty_rect = Rect {
        x: 10.,
        y: 200.,
        w: 320.,
        h: 64.,
    };
    let mut targets = vec![
        model::Target {
            role: "row".into(),
            label: String::new(),
            rect: row_rect,
            ..Default::default()
        },
        model::Target {
            role: "item".into(),
            label: String::new(),
            rect: empty_rect,
            ..Default::default()
        },
        model::Target {
            role: "button".into(),
            label: "Send".into(),
            rect: Rect {
                x: 400.,
                y: 500.,
                w: 80.,
                h: 32.,
            },
            ..Default::default()
        },
        model::Target {
            role: "textbox".into(),
            label: "Text field".into(),
            editable: true,
            rect: Rect {
                x: 100.,
                y: 500.,
                w: 280.,
                h: 32.,
            },
            ..Default::default()
        },
    ];
    let spans = vec![
        model::Span {
            text: "12:15 PM".into(),
            rect: Rect {
                x: 240.,
                y: 108.,
                w: 70.,
                h: 18.,
            },
        },
        model::Span {
            text: "Kind Patches".into(),
            rect: Rect {
                x: 60.,
                y: 108.,
                w: 140.,
                h: 18.,
            },
        },
        model::Span {
            text: "Outside row".into(),
            rect: Rect {
                x: 60.,
                y: 400.,
                w: 100.,
                h: 18.,
            },
        },
    ];
    label_unnamed_targets(&mut targets, &spans);
    assert_eq!(targets.len(), 3);
    assert_eq!(targets[0].label, "Kind Patches");
    assert_eq!(targets[0].context, "12:15 PM");
    assert_eq!(targets[1].label, "Send");
    assert_eq!(targets[2].label, "Text field");
}

#[test]
fn nested_aria_row_and_item_wrappers_collapse_to_one_target() {
    let outer = Rect {
        x: 10.,
        y: 100.,
        w: 360.,
        h: 72.,
    };
    let mid = Rect {
        x: 14.,
        y: 102.,
        w: 352.,
        h: 68.,
    };
    let inner = Rect {
        x: 18.,
        y: 104.,
        w: 344.,
        h: 64.,
    };
    let other_row = Rect {
        x: 10.,
        y: 260.,
        w: 360.,
        h: 72.,
    };
    let mut targets = vec![
        model::Target {
            role: "row".into(),
            label: "Kind Patches".into(),
            context: "Unread".into(),
            rect: outer,
            ..Default::default()
        },
        model::Target {
            role: "row".into(),
            label: "Kind Patches".into(),
            rect: mid,
            ..Default::default()
        },
        model::Target {
            role: "item".into(),
            label: "kind patches".into(),
            rect: inner,
            ..Default::default()
        },
        model::Target {
            role: "row".into(),
            label: "Kind Patches".into(),
            rect: other_row,
            ..Default::default()
        },
    ];
    label_unnamed_targets(&mut targets, &[]);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].role, "item");
    assert_eq!(targets[0].rect, inner);
    assert_eq!(targets[0].context, "Unread");
    assert_eq!(targets[1].rect, other_row);

    // When a native button sits inside a wrapper row with the same label, the button wins.
    let mut with_button = vec![
        model::Target {
            role: "row".into(),
            label: "Open".into(),
            context: "Row context".into(),
            rect: outer,
            ..Default::default()
        },
        model::Target {
            role: "button".into(),
            label: "Open".into(),
            rect: Rect {
                x: 280.,
                y: 120.,
                w: 70.,
                h: 32.,
            },
            ..Default::default()
        },
    ];
    label_unnamed_targets(&mut with_button, &[]);
    assert_eq!(with_button.len(), 1);
    assert_eq!(with_button[0].role, "button");
    assert_eq!(with_button[0].context, "Row context");
}

#[test]
fn whatsapp_style_outer_row_and_verbose_inner_cell_collapse_to_one_target() {
    let outer_rect = Rect {
        x: 100.,
        y: 200.,
        w: 443.,
        h: 72.,
    };
    let title_rect = Rect {
        x: 100.,
        y: 208.,
        w: 443.,
        h: 27.,
    };
    let preview_rect = Rect {
        x: 100.,
        y: 210.,
        w: 443.,
        h: 22.,
    };
    let menu_rect = Rect {
        x: 500.,
        y: 212.,
        w: 32.,
        h: 32.,
    };
    let mut targets = vec![
        model::Target {
            role: "row".into(),
            label: String::new(),
            rect: outer_rect,
            ..Default::default()
        },
        model::Target {
            role: "row".into(),
            label: "3 unread messages Facebook Thursday".into(),
            rect: title_rect,
            ..Default::default()
        },
        model::Target {
            role: "item".into(),
            label: "Did you just log in on a new device?".into(),
            rect: preview_rect,
            ..Default::default()
        },
        model::Target {
            role: "button".into(),
            label: "Menu".into(),
            rect: menu_rect,
            ..Default::default()
        },
    ];
    let spans = vec![
        model::Span {
            text: "Facebook".into(),
            rect: Rect {
                x: 160.,
                y: 210.,
                w: 80.,
                h: 18.,
            },
        },
        model::Span {
            text: "Thursday".into(),
            rect: Rect {
                x: 470.,
                y: 210.,
                w: 60.,
                h: 18.,
            },
        },
        model::Span {
            text: "Did you just log in on a new device?".into(),
            rect: Rect {
                x: 160.,
                y: 242.,
                w: 260.,
                h: 18.,
            },
        },
    ];
    label_unnamed_targets(&mut targets, &spans);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].label, "Facebook");
    assert_eq!(targets[0].rect, title_rect);
    assert!(
        targets[0]
            .context
            .contains("3 unread messages Facebook Thursday"),
        "context was: {}",
        targets[0].context
    );
    assert_eq!(targets[1].role, "button");
    assert_eq!(targets[1].label, "Menu");
}

#[test]
fn ignore_covering_window_allows_same_app_popups_but_blocks_foreign_and_private() {
    assert!(ignore_covering_window(
        true, false, false, false, "AnyClass", false
    ));
    assert!(ignore_covering_window(
        false,
        true,
        false,
        true,
        "Chrome_WidgetWin_1",
        false
    ));
    assert!(ignore_covering_window(
        false,
        true,
        true,
        false,
        "Chrome_WidgetWin_1",
        false
    ));
    assert!(ignore_covering_window(
        false,
        true,
        false,
        false,
        "tooltips_class32",
        false
    ));
    assert!(!ignore_covering_window(
        false,
        true,
        false,
        false,
        "Chrome_WidgetWin_1",
        false
    ));
    assert!(!ignore_covering_window(
        false,
        true,
        true,
        true,
        "tooltips_class32",
        true
    ));
    assert!(!ignore_covering_window(
        false,
        false,
        true,
        true,
        "tooltips_class32",
        false
    ));
}

#[test]
fn capture_withheld_tag_maps_fixed_categories_without_leaking_text() {
    assert_eq!(
        capture_withheld_tag("Move covering windows away before screen capture"),
        " (pixels withheld: covered)"
    );
    assert_eq!(
        capture_withheld_tag("Target unavailable"),
        " (pixels withheld: z-order)"
    );
    assert_eq!(
        capture_withheld_tag("Keep the target window on one display"),
        " (pixels withheld: spanning)"
    );
    assert_eq!(
        capture_withheld_tag("Display unavailable"),
        " (pixels withheld: display)"
    );
    assert_eq!(
        capture_withheld_tag("Unsupported display rotation"),
        " (pixels withheld: rotation)"
    );
    assert_eq!(
        capture_withheld_tag("No desktop frame"),
        " (pixels withheld: timeout)"
    );
    assert_eq!(
        capture_withheld_tag("DXGI_ERROR_WAIT_TIMEOUT (0x887A0027)"),
        " (pixels withheld: timeout)"
    );
    assert_eq!(
        capture_withheld_tag("Secret Window Title failed unexpectedly"),
        " (pixels withheld)"
    );
}

#[test]
fn maskable_floating_overlay_masks_small_topmost_helpers_only() {
    let target = Rect {
        x: 0.,
        y: 0.,
        w: 3840.,
        h: 2088.,
    };
    let pill = Rect {
        x: 3491.,
        y: 1884.,
        w: 344.,
        h: 199.,
    };
    assert!(maskable_floating_overlay(pill, target, true, true, false));
    assert!(!maskable_floating_overlay(pill, target, true, true, true));
    assert!(!maskable_floating_overlay(pill, target, false, true, false));
    assert!(!maskable_floating_overlay(pill, target, true, false, false));
    let huge = Rect {
        x: 0.,
        y: 0.,
        w: 1600.,
        h: 1000.,
    };
    assert!(!maskable_floating_overlay(huge, target, true, true, false));
}

#[test]
fn mask_bgra_rects_blacks_out_only_overlay_region() {
    let mut pixels = vec![200u8; 4 * 4 * 4];
    let overlay = Rect {
        x: 11.,
        y: 22.,
        w: 2.,
        h: 2.,
    };
    mask_bgra_rects(&mut pixels, 4, 4, 10, 20, &[overlay]);
    let at = |x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(0, 0), [200, 200, 200, 200]);
    assert_eq!(at(1, 2), [0, 0, 0, 255]);
    assert_eq!(at(2, 3), [0, 0, 0, 255]);
    assert_eq!(at(3, 3), [200, 200, 200, 200]);
}

#[test]
fn prefer_cursor_free_uia_click_allows_native_controls_and_skips_web_documents() {
    for role in ["tab", "button", "menuitem", "checkbox", "radio"] {
        assert!(
            prefer_cursor_free_uia_click(role, false, false, false),
            "{role} outside web doc should allow cursor-free UIA click"
        );
        assert!(
            !prefer_cursor_free_uia_click(role, false, false, true),
            "{role} inside web doc must fall back to pointer click"
        );
        assert!(
            !prefer_cursor_free_uia_click(role, true, false, false),
            "editable {role} must fall back to pointer click"
        );
        assert!(
            !prefer_cursor_free_uia_click(role, false, true, false),
            "protected {role} must never cursor-free invoke"
        );
    }
    for role in ["row", "item", "link", "textbox", "notepad-editor", "document-editor"] {
        assert!(
            !prefer_cursor_free_uia_click(role, false, false, false),
            "{role} must use real pointer click"
        );
    }
}

#[test]
fn vertical_tab_container_matches_edge_vivaldi_and_zen_tab_lists() {
    for name in [
        "Tabs",
        "Tab strip",
        "Tab bar",
        "Vertical tabs",
        "Open tabs",
        "Edge Vertical Tab List",
    ] {
        assert!(is_vertical_tab_container(name), "should match {name}");
    }
    for rejected in [
        "",
        "Bookmarks",
        "Address and search bar",
        "Table of contents",
        "Table list",
    ] {
        assert!(!is_vertical_tab_container(rejected), "should reject {rejected}");
    }
}

#[test]
fn electron_nested_list_and_button_wrappers_collapse_cleanly() {
    let channel_rect = Rect {
        x: 12.,
        y: 180.,
        w: 220.,
        h: 32.,
    };
    let inner_rect = Rect {
        x: 16.,
        y: 182.,
        w: 212.,
        h: 28.,
    };
    let sibling_rect = Rect {
        x: 12.,
        y: 220.,
        w: 220.,
        h: 32.,
    };
    // Case 1: Electron ListItem/TreeItem ("button") + inner duplicate Button with same label.
    let mut dup_buttons = vec![
        model::Target {
            role: "button".into(),
            label: "general".into(),
            context: "Channel".into(),
            rect: channel_rect,
            ..Default::default()
        },
        model::Target {
            role: "button".into(),
            label: "general".into(),
            rect: inner_rect,
            ..Default::default()
        },
        model::Target {
            role: "button".into(),
            label: "general".into(),
            rect: sibling_rect,
            ..Default::default()
        },
    ];
    label_unnamed_targets(&mut dup_buttons, &[]);
    assert_eq!(dup_buttons.len(), 2);
    assert_eq!(dup_buttons[0].rect, inner_rect);
    assert_eq!(dup_buttons[0].context, "Channel");
    assert_eq!(dup_buttons[1].rect, sibling_rect);

    // Case 2: Slack/Discord TreeItem ("button") with verbose unread label + same-sized inner "item".
    let mut unread_channel = vec![
        model::Target {
            role: "button".into(),
            label: "general, 2 unread messages".into(),
            rect: channel_rect,
            ..Default::default()
        },
        model::Target {
            role: "item".into(),
            label: "general".into(),
            rect: inner_rect,
            ..Default::default()
        },
    ];
    label_unnamed_targets(&mut unread_channel, &[]);
    assert_eq!(unread_channel.len(), 1);
    assert_eq!(unread_channel[0].role, "button");
    assert_eq!(unread_channel[0].label, "general");
    assert!(unread_channel[0].context.contains("2 unread messages"));
}

#[test]
fn whatsapp_emoji_image_span_never_eats_row_title() {
    let outer1 = Rect {
        x: -1849.,
        y: 1048.,
        w: 565.,
        h: 84.,
    };
    let outer2 = Rect {
        x: -1849.,
        y: 1048.,
        w: 565.,
        h: 80.,
    };
    let title_rect = Rect {
        x: -1754.,
        y: 1062.,
        w: 443.,
        h: 27.,
    };
    let verbose = "Kind Patches Wednesday Get the most out of your Kind Patches. Consistency is key. 💚 Wear your patches every day";
    let mut targets = vec![
        model::Target {
            role: "row".into(),
            label: verbose.into(),
            rect: outer1,
            ..Default::default()
        },
        model::Target {
            role: "row".into(),
            label: verbose.into(),
            rect: outer2,
            ..Default::default()
        },
        model::Target {
            role: "item".into(),
            label: String::new(),
            rect: outer2,
            ..Default::default()
        },
        model::Target {
            role: "row".into(),
            label: "Kind Patches Wednesday".into(),
            rect: title_rect,
            ..Default::default()
        },
    ];
    let spans = vec![model::Span {
        text: "💚".into(),
        rect: Rect {
            x: -1349.,
            y: 1091.,
            w: 23.,
            h: 23.,
        },
    }];
    label_unnamed_targets(&mut targets, &spans);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].label, "Kind Patches Wednesday");
    assert_eq!(targets[0].rect, title_rect);
}

#[test]
fn own_ui_clicks_and_slide_off_do_not_trigger_resume_loop_while_external_input_takes_over() {
    // Clicking or moving over Hover's own floating widget/Console never pauses Hover.
    assert!(ignore_own_ui_pointer(
        true,
        PointerHookAction::Takeover,
        None
    ));
    assert!(ignore_own_ui_pointer(true, PointerHookAction::Move, None));

    // Sliding the hand off Hover's Send/Resume button onto the desktop within 600ms
    // does not immediately re-pause Hover.
    assert!(ignore_own_ui_pointer(
        false,
        PointerHookAction::Move,
        Some(180)
    ));
    assert!(ignore_own_ui_pointer(
        false,
        PointerHookAction::Move,
        Some(600)
    ));

    // Clicking or scrolling anywhere outside Hover's window ALWAYS takes over immediately,
    // even 10ms after clicking Resume.
    assert!(!ignore_own_ui_pointer(
        false,
        PointerHookAction::Takeover,
        Some(10)
    ));

    // Moving the mouse on the desktop after the 600ms slide-off window triggers normal takeover.
    assert!(!ignore_own_ui_pointer(
        false,
        PointerHookAction::Move,
        Some(601)
    ));
    assert!(!ignore_own_ui_pointer(false, PointerHookAction::Move, None));
}
