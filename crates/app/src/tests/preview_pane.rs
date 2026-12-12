//! GPUI tests: the preview pane and Quick Look.

use super::*;
use crate::explorer::{PreviewBody, PreviewData};

#[gpui::test]
fn folder_preview_shows_first_picture_and_switches_in_place(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![dir("album")]);
    let dir = Path::new(r"C:\p\album");
    fs.insert_dir(
        dir.to_str().unwrap(),
        vec![
            file("0000.txt", 1),
            file("0002.png", 100),
            file("0001.png", 100),
        ],
    );
    for name in ["0001.png", "0002.png"] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(8, 12)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        fs.set_content(&dir.join(name), bytes.into_inner());
    }
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    view.update(cx, |v, cx| {
        v.display.preview_pane = true;
        cx.notify();
    });
    cx.simulate_keystrokes("down");
    let shown = |name: &'static str| {
        move |v: &Explorer, cx: &App| {
            matches!(v.preview.read(cx).shown().map(|p| &p.body),Some(PreviewBody::Folder{entries,pictures,..})
            if pictures.image.is_some() && pictures.selected.is_some_and(|i| entries[i].name.as_ref()==name))
        }
    };
    wait_until_app(cx, &view, "folder cover", shown("0001.png"));
    click_drawn(cx, "preview-row-2");
    wait_until_app(cx, &view, "folder pane switch", shown("0002.png"));
    cx.simulate_keystrokes("space");
    click_drawn(cx, "preview-row-1");
    wait_until_app(cx, &view, "folder quick look switch", shown("0001.png"));
    assert!(view.update(cx, |v, _| v.quick_look.open));
}

#[gpui::test]
fn archive_images_switch_in_both_previews(cx: &mut TestAppContext) {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().to_str().unwrap();
    let path = temp.path().join("pictures.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for n in 1..=2 {
        zip.start_file(format!("{n}.png"), zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(n * 8, 6)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        zip.write_all(bytes.get_ref()).unwrap();
    }
    drop(zip.finish().unwrap());
    let fs = FakeFs::new();
    let data = std::fs::read(&path).unwrap();
    fs.insert_dir(dir, vec![file("pictures.zip", data.len() as u64)]);
    fs.set_content(&path, data);
    let (view, cx) = setup(cx, fs, Arc::default(), dir);
    wait_until(cx, &view, "load", loaded(dir));
    view.update(cx, |v, cx| {
        v.display.preview_pane = true;
        cx.notify();
    });
    cx.simulate_keystrokes("down");
    let shown = |ix| move |v: &Explorer, cx: &App| matches!(v.preview.read(cx).shown().map(|p| &p.body), Some(PreviewBody::Archive(a)) if a.pictures.selected == Some(ix) && a.pictures.image.is_some());
    wait_until_app(cx, &view, "automatic cover", shown(0));
    click_drawn(cx, "archive-row-1");
    wait_until_app(cx, &view, "pane second image", shown(1));
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert!(view.update(cx, |v, _| v.quick_look.open));
    click_drawn(cx, "archive-row-0");
    wait_until_app(cx, &view, "quick look first image", shown(0));
    click_drawn(cx, "archive-row-1");
    wait_until_app(cx, &view, "quick look second image", shown(1));
    view.update(cx, |v, cx| {
        v.preview.update(cx, |pane, cx| {
            pane.select_list_image(0, cx);
            pane.select_list_image(1, cx);
        });
    });
    wait_until_app(cx, &view, "last selection wins", shown(1));
}

/// The preview pane shows the selection, not the keyboard cursor: once nothing is selected
/// (Esc here), it goes back to its empty state.
#[gpui::test]
fn preview_pane_empties_when_the_selection_is_cleared(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![file("a.txt", 5), file("b.txt", 5)]);
    fs.set_content(Path::new(r"C:\p\a.txt"), b"hello".to_vec());
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    view.update(cx, |v, cx| {
        v.display.preview_pane = true;
        cx.notify();
    });
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "a.txt previewed", |v, cx| {
        v.preview
            .read(cx)
            .shown()
            .is_some_and(|p| p.entry.name.as_ref() == "a.txt")
    });
    cx.simulate_keystrokes("escape");
    wait_until_app(cx, &view, "preview cleared", |v, cx| {
        v.selection.is_empty() && v.preview.read(cx).shown().is_none()
    });
    // The cursor is still on a.txt (arrow keys continue from there); selecting it again brings the
    // preview back.
    cx.simulate_keystrokes("ctrl-space");
    wait_until_app(cx, &view, "a.txt previewed again", |v, cx| {
        v.preview
            .read(cx)
            .shown()
            .is_some_and(|p| p.entry.name.as_ref() == "a.txt")
    });
}

/// Quick Look's buttons: next moves the cursor like ↓ and the card follows; an item without a
/// preview offers Open; Open on a folder enters it and closes Quick Look.
#[gpui::test]
fn quick_look_buttons_move_and_open(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\q",
        vec![dir("sub"), file("a.txt", 5), file("b.bin", 4)],
    );
    fs.insert_dir(r"C:\q\sub", vec![file("inner.txt", 1)]);
    fs.set_content(Path::new(r"C:\q\a.txt"), b"hello".to_vec());
    fs.set_content(Path::new(r"C:\q\b.bin"), vec![0, 1, 2, 3]);
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    cx.simulate_keystrokes("down space");
    let previewing = |name: &'static str| {
        move |v: &Explorer, cx: &App| {
            v.preview
                .read(cx)
                .shown()
                .is_some_and(|p| p.entry.name.as_ref() == name)
        }
    };
    wait_until_app(cx, &view, "folder preview", previewing("sub"));
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} should be drawn"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "ql-next-item");
    wait_until_app(cx, &view, "next item", previewing("a.txt"));
    assert!(
        view.update(cx, |v, _| v.quick_look.open),
        "Quick Look stays open"
    );
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["a.txt"]);
    // Nothing to show: a large icon and an Open button instead of a blank card.
    click(cx, "ql-next-item");
    wait_until_app(cx, &view, "binary file", |v, cx| {
        v.preview
            .read(cx)
            .shown()
            .is_some_and(|p| matches!(p.body, PreviewBody::Nothing))
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-empty-open").is_some());
    cx.simulate_keystrokes("up up");
    wait_until_app(cx, &view, "back on the folder", previewing("sub"));
    click(cx, "ql-open");
    wait_until(cx, &view, "entered", loaded(r"C:\q\sub"));
    assert!(!view.update(cx, |v, _| v.quick_look.open));
}

/// Ctrl+Shift+Enter in Quick Look is its Open with button: the app chooser for the file. On a
/// folder, or with Quick Look closed, it does nothing (#795).
#[gpui::test]
fn ctrl_shift_enter_opens_with_in_quick_look(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\q", vec![dir("sub"), file("a.txt", 5)]);
    fs.set_content(Path::new(r"C:\q\a.txt"), b"hello".to_vec());
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    let previewing = |name: &'static str| {
        move |v: &Explorer, cx: &App| {
            v.preview
                .read(cx)
                .shown()
                .is_some_and(|p| p.entry.name.as_ref() == name)
        }
    };

    // Quick Look closed: the key is not for it.
    cx.simulate_keystrokes("down down ctrl-shift-enter");
    // On a folder, which has no Open with button.
    cx.simulate_keystrokes("up space");
    wait_until_app(cx, &view, "sub previewed", previewing("sub"));
    cx.simulate_keystrokes("ctrl-shift-enter");
    // On the file.
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "a.txt previewed", previewing("a.txt"));
    cx.simulate_keystrokes("ctrl-shift-enter");
    wait_shell("choose another app", || !shell.chose_app.lock().is_empty());
    cx.run_until_parked();
    assert_eq!(
        *shell.chose_app.lock(),
        [PathBuf::from(r"C:\q\a.txt")],
        "once, from the file in Quick Look"
    );
}

#[gpui::test]
fn space_opens_quick_look_with_text_preview(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\q",
        vec![file("a.txt", 11), file("b.bin", 4), file("c.md", 14)],
    );
    fs.set_content(Path::new(r"C:\q\a.txt"), b"hello\nworld".to_vec());
    fs.set_content(Path::new(r"C:\q\b.bin"), vec![0, 1, 2, 3]);
    fs.set_content(Path::new(r"C:\q\c.md"), b"# Title\n- item".to_vec());
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    cx.simulate_keystrokes("down space");
    assert!(view.update(cx, |v, _| v.quick_look.open));
    wait_until_app(cx, &view, "text preview", |v, cx| {
        matches!(
            v.preview.read(cx).shown().map(|p| &p.body),
            Some(body) if body.text().is_some_and(|t| t.contains("world"))
        )
    });
    // Down to the next item: a binary file has nothing to preview.
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "binary file", |v, cx| {
        v.preview.read(cx).shown().is_some_and(|p| {
            p.entry.name.as_ref() == "b.bin" && matches!(p.body, PreviewBody::Nothing)
        })
    });
    // Markdown gets its own layout.
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "Markdown preview", |v, cx| {
        matches!(
            v.preview.read(cx).shown().map(|p| &p.body),
            Some(PreviewBody::Markdown(doc, _)) if matches!(
                doc.blocks.first(),
                Some(arke_core::markdown::Block::Heading { level: 1, text }) if text.text == "Title"
            )
        )
    });
    cx.simulate_keystrokes("up");
    // Esc closes Quick Look first; the selection stays.
    cx.simulate_keystrokes("escape");
    assert!(!view.update(cx, |v, _| v.quick_look.open));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["b.bin"]);
    // During type-to-select, space is part of the name.
    cx.simulate_keystrokes("a space");
    assert!(!view.update(cx, |v, _| v.quick_look.open));
}

/// The Markdown preview draws the pictures given by a path inside the file's own folder, and no
/// other (#554): not `..`, not an absolute or network path, not a web address, not a file that
/// isn't there. Those keep showing their description.
#[gpui::test]
fn markdown_preview_draws_pictures_from_its_own_folder_only(cx: &mut TestAppContext) {
    let png = |width: u32, height: u32| {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([10, 120, 200, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    };
    let markdown = "# Pictures\n\n![logo](img/a.png)\n\n![up](../up.png)\n\n\
        ![abs](C:\\abs.png)\n\n![net](//srv/share/n.png)\n\n![web](https://example.com/w.png)\n\n\
        ![gone](gone.png)\n\n<img src=\"b.png\" alt=\"html picture\">\n";
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\q\docs", vec![file("a.md", 300)]);
    fs.set_content(Path::new(r"C:\q\docs\a.md"), markdown.as_bytes().to_vec());
    fs.set_content(Path::new(r"C:\q\docs\img\a.png"), png(8, 6));
    fs.set_content(Path::new(r"C:\q\docs\b.png"), png(4, 4));
    fs.set_content(Path::new(r"C:\q\up.png"), png(4, 4));
    fs.set_content(Path::new(r"C:\abs.png"), png(4, 4));
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\q\docs");
    wait_until(cx, &view, "load", loaded(r"C:\q\docs"));
    view.update(cx, |v, cx| {
        v.display.preview_pane = true;
        cx.notify();
    });
    cx.simulate_keystrokes("down");
    let pictures = |v: &Explorer, cx: &App| match v.preview.read(cx).shown().map(|p| &p.body) {
        Some(PreviewBody::Markdown(_, images)) => {
            let mut keys: Vec<_> = images.keys().cloned().collect();
            keys.sort();
            keys
        }
        _ => Vec::new(),
    };
    wait_until_app(cx, &view, "pictures decoded", |v, cx| {
        !pictures(v, cx).is_empty()
    });
    assert_eq!(
        view.update(cx, |v, cx| pictures(v, cx)),
        ["b.png", "img/a.png"]
    );
    // Drawn with the pictures in place (and again in Quick Look).
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.simulate_keystrokes("space");
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(view.update(cx, |v, _| v.quick_look.open));
}

/// Quick Look owns the wheel while open (the list underneath doesn't scroll), and once it's
/// closed, however that happens, a plain click only selects; it never pops up again.
#[gpui::test]
fn quick_look_owns_the_wheel_and_closes_for_good(cx: &mut TestAppContext) {
    use gpui::{Modifiers, ScrollDelta, ScrollEvent, point, px};
    let fs = FakeFs::new();
    fs.insert_many(r"C:\q", 200);
    fs.insert_many(r"C:\other", 3);
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let over_list = list.origin + point(px(80.), px(100.));
    let wheel = |cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: over_list,
            delta: ScrollDelta::Lines(point(0., -5.)),
            ..ScrollEvent::default()
        });
    };
    let scrolled = |cx: &mut VisualTestContext| view.update(cx, |v, _| v.list_scroll_for_test().y);

    // The wheel scrolls the list normally...
    cx.simulate_keystrokes("down");
    wheel(cx);
    assert!(
        scrolled(cx) < px(0.),
        "the wheel should scroll the plain list"
    );
    // ...but not while Quick Look is open.
    cx.simulate_keystrokes("space");
    assert!(view.update(cx, |v, _| v.quick_look.open));
    cx.run_until_parked();
    let before = scrolled(cx);
    wheel(cx);
    assert_eq!(scrolled(cx), before, "list scrolled behind Quick Look");

    // Esc closes it; a plain click afterwards only selects.
    cx.simulate_keystrokes("escape");
    assert!(!view.update(cx, |v, _| v.quick_look.open));
    let row_h = view.update(cx, |v, _| v.row_height());
    let row = |n: f32| list.origin + point(px(80.), row_h * n);
    cx.simulate_click(row(2.5), Modifiers::default());
    assert!(
        !view.update(cx, |v, _| v.quick_look.open),
        "click reopened Quick Look"
    );

    // Leaving the folder closes it too, rather than hiding it until the next click.
    cx.simulate_keystrokes("space");
    assert!(view.update(cx, |v, _| v.quick_look.open));
    view.update(cx, |v, cx| {
        v.navigate(PathBuf::from(r"C:\other"), NavKind::New, cx);
    });
    wait_until(cx, &view, "other folder", loaded(r"C:\other"));
    assert!(!view.update(cx, |v, _| v.quick_look.open));
    cx.simulate_click(row(0.5), Modifiers::default());
    cx.run_until_parked();
    assert!(
        !view.update(cx, |v, _| v.quick_look.open),
        "click reopened Quick Look"
    );

    // So does switching to another window.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes("space");
    assert!(view.update(cx, |v, _| v.quick_look.open));
    cx.deactivate_window();
    assert!(!view.update(cx, |v, _| v.quick_look.open));
}

/// A read of the preview lands in the preview alone: it redraws, and the pane around it (its
/// list, toolbar and status row) isn't asked to.
#[gpui::test]
fn a_landing_preview_redraws_only_the_preview(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![file("a.txt", 5), file("b.txt", 5)]);
    fs.set_content(Path::new(r"C:\p\a.txt"), b"hello".to_vec());
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    view.update(cx, |v, cx| {
        v.display.preview_pane = true;
        cx.notify();
    });
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "a.txt read", |v, cx| {
        v.preview.read(cx).shown().is_some_and(|p| {
            p.entry.name.as_ref() == "a.txt" && matches!(p.body, PreviewBody::Text { .. })
        })
    });
    cx.run_until_parked();

    let preview = view.read_with(cx, |v, _| v.preview.clone());
    let pane_notified = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let preview_notified = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let _pane = {
        let count = std::rc::Rc::clone(&pane_notified);
        cx.update(|_, cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)))
    };
    let _preview = {
        let count = std::rc::Rc::clone(&preview_notified);
        cx.update(|_, cx| cx.observe(&preview, move |_, _| count.set(count.get() + 1)))
    };

    view.update(cx, |v, cx| {
        v.preview_landed_for_test(PreviewData::Unreadable("gone".into()), cx);
    });
    cx.run_until_parked();

    assert!(
        preview.read_with(cx, |p, _| p
            .shown()
            .is_some_and(|p| matches!(p.body, PreviewBody::Unreadable(_)))),
        "the read landed"
    );
    assert!(preview_notified.get() >= 1, "the preview redrew");
    assert_eq!(pane_notified.get(), 0, "the pane was asked to redraw");
}
