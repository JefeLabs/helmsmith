//! The terminal's screen: what it draws, what it answers, and what it never answers.

use std::time::{Duration, Instant};

use helmsmith_terminals_model::{
    grid_size_for, row_segments, Copied, GridPoint, GridSize, Palette, Rgb, Screen, SelectKind,
    MAX_OSC_BYTES, SCROLLBACK_LINES,
};

fn test_palette() -> Palette {
    Palette::for_theme(
        true,
        Rgb(0xdd, 0xdd, 0xdd),
        Rgb(0x11, 0x11, 0x11),
        Rgb(0x55, 0x99, 0xff),
        Rgb(0x33, 0x44, 0x55),
    )
}

fn screen(cols: u16, rows: u16) -> Screen {
    Screen::new(GridSize { cols, rows }, test_palette())
}

/// The frame's first `rows` lines as text, each right-trimmed.
fn text_of(screen: &Screen) -> Vec<String> {
    screen
        .frame()
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .filter(|cell| !cell.style.spacer)
                .map(|cell| cell.ch)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn bytes_split_mid_sequence_draw_as_one() {
    let mut screen = screen(20, 3);
    let whole = "\x1b[31mré\x1b[0m".as_bytes();
    // Byte 4 is inside the escape; byte 7 is inside the é's two bytes.
    for part in [&whole[..4], &whole[4..7], &whole[7..]] {
        screen.feed(part);
    }
    let frame = screen.frame();
    assert_eq!(frame.rows[0][0].ch, 'r');
    assert_eq!(frame.rows[0][1].ch, 'é');
    assert_eq!(frame.rows[0][0].fg, test_palette().ansi[1]);
}

#[test]
fn a_cursor_position_request_is_answered() {
    let mut screen = screen(20, 3);
    screen.feed(b"\x1b[6n");
    assert_eq!(screen.take_replies(), b"\x1b[1;1R".to_vec());
    assert!(screen.take_replies().is_empty());
}

#[test]
fn osc52_copy_is_taken_and_paste_is_never_answered() {
    let mut screen = screen(20, 3);
    screen.feed(b"\x1b]52;c;aGk=\x07");
    assert_eq!(
        screen.take_copied(),
        Some(Copied {
            text: "hi".into(),
            primary: false
        })
    );
    screen.feed(b"\x1b]52;s;aGk=\x07");
    assert_eq!(
        screen.take_copied(),
        Some(Copied {
            text: "hi".into(),
            primary: true
        })
    );
    screen.feed(b"\x1b]52;c;?\x07");
    assert!(screen.take_replies().is_empty());
    assert_eq!(screen.take_copied(), None);
}

#[test]
fn a_replay_is_drawn_but_never_answered() {
    for query in [&b"\x1b[6n"[..], b"\x1b]11;?\x07"] {
        let mut screen = screen(20, 3);
        screen.reset();
        screen.feed_replay(query);
        screen.end_replay();
        assert!(screen.take_replies().is_empty());
    }

    let mut screen = screen(20, 3);
    screen.reset();
    screen.feed_replay(b"\x1b]52;c;aGk=\x07");
    screen.end_replay();
    assert_eq!(screen.take_copied(), None);

    let mut screen = self::screen(20, 3);
    screen.reset();
    screen.feed_replay(b"old");
    assert!(text_of(&screen)[0].starts_with("old"));
    screen.end_replay();
    screen.feed(b"\x1b[6n");
    assert_eq!(screen.take_replies(), b"\x1b[1;4R".to_vec());
}

#[test]
fn a_reset_drops_a_sequence_half_parsed_before_it() {
    let mut screen = screen(20, 3);
    screen.feed(b"\x1b[3");
    screen.reset();
    screen.feed_replay(b"1mx");
    screen.end_replay();
    // The `1m` is text, not the end of the escape cut by the reset.
    assert!(text_of(&screen)[0].starts_with("1mx"));
}

#[test]
fn a_replay_that_ends_inside_a_synchronized_update_is_never_answered() {
    let mut screen = screen(20, 3);
    screen.reset();
    screen.feed_replay(b"\x1b[?2026h\x1b[6nx");
    screen.end_replay();
    assert!(screen.take_replies().is_empty());
    assert!(text_of(&screen)[0].starts_with('x'));
    assert_eq!(screen.sync_deadline(), None);
}

#[test]
fn an_unfinished_synchronized_update_is_drawn_after_its_deadline() {
    let mut screen = screen(20, 3);
    let before = Instant::now();
    screen.feed(b"\x1b[?2026hlate");
    assert!(!text_of(&screen)[0].contains("late"));
    let Some(deadline) = screen.sync_deadline() else {
        panic!("an open synchronized update has a deadline");
    };
    assert!(deadline <= Instant::now() + Duration::from_millis(150));
    assert!(deadline >= before);
    screen.flush_sync();
    assert!(text_of(&screen)[0].starts_with("late"));
    assert_eq!(screen.sync_deadline(), None);
}

#[test]
fn a_colour_a_program_sets_is_drawn_and_answered() {
    let mut screen = screen(20, 3);
    screen.feed(b"\x1b]11;?\x07");
    assert_eq!(
        String::from_utf8_lossy(&screen.take_replies()),
        "\x1b]11;rgb:1111/1111/1111\x07"
    );

    screen.feed(b"\x1b]11;#102030\x07");
    screen.feed(b"\x1b]11;?\x07");
    assert_eq!(
        String::from_utf8_lossy(&screen.take_replies()),
        "\x1b]11;rgb:1010/2020/3030\x07"
    );
    assert_eq!(screen.frame().rows[2][5].bg, Rgb(0x10, 0x20, 0x30));

    screen.feed(b"\x1b]4;1;#00ff00\x07");
    screen.feed(b"\x1b[31mr");
    assert_eq!(screen.frame().rows[0][0].fg, Rgb(0, 255, 0));
}

#[test]
fn a_text_area_size_request_is_answered_from_the_cells() {
    let mut screen = screen(20, 3);
    screen.resize(GridSize { cols: 10, rows: 4 }, (8, 16));
    screen.feed(b"\x1b[14t");
    assert_eq!(
        String::from_utf8_lossy(&screen.take_replies()),
        "\x1b[4;64;80t"
    );
}

#[test]
fn a_wide_character_starts_a_new_segment_at_its_column() {
    let mut screen = screen(10, 2);
    screen.feed("日本x".as_bytes());
    let frame = screen.frame();
    let segments = row_segments(&frame.rows[0]);
    let cols: Vec<u16> = segments.iter().take(3).map(|s| s.col).collect();
    assert_eq!(cols, vec![0, 2, 4]);
    assert_eq!(segments[0].text, "日");
    assert_eq!(segments[1].text, "本");
    assert!(segments[2].text.starts_with('x'));
    // Each run's byte lengths cover its segment's text.
    for segment in &segments {
        let total: usize = segment.runs.iter().map(|run| run.0).sum();
        assert_eq!(total, segment.text.len());
    }
}

#[test]
fn scrollback_is_bounded() {
    let mut screen = screen(10, 3);
    for n in 0..12_000 {
        screen.feed(format!("{n}\r\n").as_bytes());
    }
    screen.scroll_lines(-20_000);
    assert_eq!(screen.frame().display_offset, SCROLLBACK_LINES);
    screen.scroll_to_bottom();
    assert_eq!(screen.frame().display_offset, 0);
    screen.scroll_lines(-2);
    assert_eq!(screen.frame().display_offset, 2);
    screen.scroll_lines(1);
    assert_eq!(screen.frame().display_offset, 1);
}

#[test]
fn inverse_cells_swap_their_colours() {
    let mut screen = screen(10, 2);
    screen.feed(b"\x1b[7mi\x1b[0mn");
    let frame = screen.frame();
    let palette = test_palette();
    assert_eq!(frame.rows[0][0].fg, palette.background);
    assert_eq!(frame.rows[0][0].bg, palette.foreground);
    assert_eq!(frame.rows[0][1].fg, palette.foreground);
    assert_eq!(frame.rows[0][1].bg, palette.background);
}

#[test]
fn a_bold_normal_colour_draws_bright() {
    let mut screen = screen(10, 2);
    screen.feed(b"\x1b[1;31mb");
    assert_eq!(screen.frame().rows[0][0].fg, test_palette().ansi[9]);
    assert!(screen.frame().rows[0][0].style.bold);
}

#[test]
fn a_selection_gives_its_text() {
    let mut screen = screen(10, 2);
    screen.feed(b"ab cd");
    screen.select(GridPoint { line: 0, col: 4 }, SelectKind::Word);
    assert_eq!(screen.selected_text().as_deref(), Some("cd"));
    assert_eq!(screen.frame().selection, vec![(0, 3..5)]);

    screen.select(GridPoint { line: 0, col: 0 }, SelectKind::Simple);
    screen.extend_selection(GridPoint { line: 0, col: 1 });
    assert_eq!(screen.selected_text().as_deref(), Some("ab"));

    screen.clear_selection();
    assert_eq!(screen.selected_text(), None);
    assert!(screen.frame().selection.is_empty());
}

#[test]
fn a_selection_in_the_scrollback_is_drawn_where_it_is_shown() {
    let mut screen = screen(10, 3);
    for n in 0..10 {
        screen.feed(format!("line{n}\r\n").as_bytes());
    }
    // The screen shows line8, line9 and the empty prompt line; line7 is one line up.
    screen.scroll_lines(-1);
    assert_eq!(text_of(&screen)[0], "line7");
    screen.select(GridPoint { line: -1, col: 0 }, SelectKind::Line);
    assert_eq!(screen.selected_text().as_deref(), Some("line7\n"));
    assert_eq!(screen.frame().selection, vec![(0, 0..10)]);
}

#[test]
fn search_counts_and_moves() {
    let mut screen = screen(20, 2);
    screen.feed(b"foo bar foo");
    assert_eq!(screen.search("FOO"), 2);
    assert_eq!(screen.frame().matches.len(), 2);
    assert_eq!(screen.next_match(true), Some((0, 2)));
    assert_eq!(screen.frame().current_match, Some((0, 0..3)));
    assert_eq!(screen.next_match(true), Some((1, 2)));
    assert_eq!(screen.frame().current_match, Some((0, 8..11)));
    assert_eq!(screen.next_match(true), Some((0, 2)));
    assert_eq!(screen.next_match(false), Some((1, 2)));
    assert_eq!(screen.search(""), 0);
    assert_eq!(screen.next_match(true), None);
    assert_eq!(screen.search("a.b"), 0);
    screen.clear_search();
    assert!(screen.frame().matches.is_empty());
    assert_eq!(screen.frame().current_match, None);
}

#[test]
fn links_are_found_and_only_http_ones() {
    let mut screen = screen(40, 4);
    screen.feed(b"see https://example.com/a).\r\n");
    assert_eq!(
        screen.link_at(GridPoint { line: 0, col: 6 }).as_deref(),
        Some("https://example.com/a")
    );
    assert_eq!(screen.link_at(GridPoint { line: 0, col: 1 }), None);
    assert_eq!(screen.link_at(GridPoint { line: 0, col: 25 }), None);

    screen.feed(b"\x1b]8;;https://example.com/b\x1b\\here\x1b]8;;\x1b\\\r\n");
    assert_eq!(
        screen.link_at(GridPoint { line: 1, col: 2 }).as_deref(),
        Some("https://example.com/b")
    );
    assert!(screen.frame().rows[1][0].style.link);

    assert_eq!(
        screen.link_span(GridPoint { line: 1, col: 0 }),
        Some(("https://example.com/b".to_owned(), 0..4))
    );
    assert_eq!(
        screen.link_span(GridPoint { line: 0, col: 6 }),
        Some(("https://example.com/a".to_owned(), 4..25))
    );

    screen.feed(b"file:///etc/passwd\r\n");
    assert_eq!(screen.link_at(GridPoint { line: 2, col: 3 }), None);

    screen.feed(b"\x1b]8;;file:///etc/passwd\x1b\\there\x1b]8;;\x1b\\");
    assert_eq!(screen.link_at(GridPoint { line: 3, col: 2 }), None);
}

#[test]
fn a_balanced_parenthesis_stays_in_a_link() {
    let mut screen = screen(60, 2);
    screen.feed(b"(https://example.com/wiki/A_(b)), done");
    assert_eq!(
        screen.link_at(GridPoint { line: 0, col: 5 }).as_deref(),
        Some("https://example.com/wiki/A_(b)")
    );
}

#[test]
fn grid_size_fits_and_never_goes_under_two_by_one() {
    assert_eq!(
        grid_size_for(0.0, 0.0, 8.0, 16.0),
        GridSize { cols: 2, rows: 1 }
    );
    assert_eq!(
        grid_size_for(100.0, 50.0, 8.0, 16.0),
        GridSize { cols: 12, rows: 3 }
    );
    assert_eq!(
        grid_size_for(100.0, 50.0, 0.0, 0.0),
        GridSize { cols: 2, rows: 1 }
    );
    assert_eq!(
        grid_size_for(1.0e9, 1.0e9, 8.0, 16.0),
        GridSize {
            cols: 1000,
            rows: 1000
        }
    );
}

#[test]
fn a_size_too_small_is_raised_and_never_panics() {
    let mut screen = screen(0, 0);
    screen.feed(b"abc\r\n");
    screen.resize(GridSize { cols: 1, rows: 0 }, (8, 16));
    screen.feed(b"de");
    assert_eq!(screen.frame().size, GridSize { cols: 2, rows: 1 });
}

#[test]
fn the_palette_has_the_256_colour_cube() {
    let palette = test_palette();
    assert_eq!(palette.indexed(16), Rgb(0, 0, 0));
    assert_eq!(palette.indexed(231), Rgb(255, 255, 255));
    assert_eq!(palette.indexed(232), Rgb(8, 8, 8));
    assert_eq!(palette.indexed(255), Rgb(238, 238, 238));
    assert_eq!(palette.indexed(3), palette.ansi[3]);
}

#[test]
fn the_cursor_is_drawn_where_it_is_and_hidden_when_asked() {
    let mut screen = screen(10, 3);
    screen.feed(b"ab");
    let Some(cursor) = screen.frame().cursor else {
        panic!("a shown cursor");
    };
    assert_eq!((cursor.line, cursor.col), (0, 2));
    screen.feed(b"\x1b[?25l");
    assert_eq!(screen.frame().cursor, None);
}

#[test]
fn an_osc_string_past_its_bound_is_dropped() {
    let mut screen = screen(20, 3);
    screen.feed(b"\x1b]52;c;");
    // Past the bound, in pieces, as a program streams it.
    let piece = vec![b'A'; 16 * 1024];
    for _ in 0..(MAX_OSC_BYTES / piece.len() + 2) {
        screen.feed(&piece);
    }
    screen.feed(b"\x07after");
    assert_eq!(screen.take_copied(), None);
    assert!(screen.take_replies().is_empty());
    let text = text_of(&screen);
    assert_eq!(text[0], "after", "nothing of the string is drawn: {text:?}");

    // A string ended by ST, and the sequences after it, still work.
    screen.feed(b"\r\n\x1b]2;");
    screen.feed(&vec![b'B'; MAX_OSC_BYTES + 10]);
    screen.feed(b"\x1b\\\x1b[31mr\x1b]52;c;aGk=\x07");
    assert_eq!(screen.frame().rows[1][0].ch, 'r');
    assert_eq!(screen.frame().rows[1][0].fg, test_palette().ansi[1]);
    assert_eq!(
        screen.take_copied(),
        Some(Copied {
            text: "hi".into(),
            primary: false
        })
    );
}

#[test]
fn an_osc_string_within_its_bound_is_whole() {
    let mut screen = screen(20, 3);
    let mut copy = b"\x1b]52;c;".to_vec();
    // 48 KiB of text is 64 KiB of base64, less the string's own start.
    copy.extend("YWFh".repeat((MAX_OSC_BYTES - 16) / 4).into_bytes());
    copy.push(0x07);
    screen.feed(&copy);
    let copied = screen.take_copied().map(|copied| copied.text.len());
    assert_eq!(copied, Some((MAX_OSC_BYTES - 16) / 4 * 3));
}

#[test]
fn matches_are_found_again_once_for_many_feeds() {
    let mut screen = screen(20, 8);
    screen.feed(b"foo\r\n");
    assert_eq!(screen.search("foo"), 1);
    for _ in 0..3 {
        screen.feed(b"foo\r\n");
    }
    assert_eq!(
        screen.frame().matches.len(),
        1,
        "not found again on each feed"
    );
    screen.update_search();
    assert_eq!(screen.frame().matches.len(), 4);
    // A move finds them again first.
    screen.feed(b"foo");
    assert_eq!(screen.next_match(true), Some((0, 5)));
}

#[test]
fn the_size_offset_and_cursor_are_read_without_a_frame() {
    let mut screen = screen(10, 3);
    for n in 0..5 {
        screen.feed(format!("{n}\r\n").as_bytes());
    }
    screen.feed(b"ab");
    let frame = screen.frame();
    assert_eq!(screen.size(), frame.size);
    assert_eq!(screen.cursor(), frame.cursor);
    screen.scroll_lines(-2);
    assert_eq!(screen.display_offset(), screen.frame().display_offset);
    assert_eq!(screen.cursor(), screen.frame().cursor);
}

#[test]
fn only_web_links_open_whatever_their_case_or_kind() {
    let mut screen = screen(60, 6);
    screen.feed(b"HTTPS://EXAMPLE.COM/UP\r\n");
    assert_eq!(
        screen.link_at(GridPoint { line: 0, col: 3 }).as_deref(),
        Some("HTTPS://EXAMPLE.COM/UP")
    );
    for (line, target) in [
        (1, "javascript:alert(1)"),
        (2, "vscode://file/x"),
        (3, "x-man-page://ls"),
    ] {
        screen.feed(format!("\x1b]8;;{target}\x1b\\here\x1b]8;;\x1b\\\r\n").as_bytes());
        assert_eq!(
            screen.link_at(GridPoint { line, col: 1 }),
            None,
            "{target} never opens"
        );
    }
    screen.feed(b"\x1b]8;;HTTPS://example.com/b\x1b\\here\x1b]8;;\x1b\\");
    assert_eq!(
        screen.link_at(GridPoint { line: 4, col: 1 }).as_deref(),
        Some("HTTPS://example.com/b")
    );
}
