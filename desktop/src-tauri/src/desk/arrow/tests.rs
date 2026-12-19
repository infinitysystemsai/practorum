use super::*;

const SCREENS: [Frame; 3] = [[0.0, 0.0, 1440.0, 900.0], [1440.0, -180.0, 1920.0, 1080.0], [200.0, 900.0, 1024.0, 768.0]];

#[test]
fn the_tip_is_at_the_point_on_every_display_with_y_turned() {
    // screen points count down from the top of the first display, AppKit's up from its bottom
    let tip = |x, y| {
        let (left, bottom) = corner((x, y), &SCREENS).unwrap();
        (left + TIP, bottom + SIDE - TIP)
    };
    assert_eq!(tip(100.0, 50.0), (100.0, 850.0));
    assert_eq!(tip(2000.0, -100.0), (2000.0, 1000.0), "a display that is higher");
    assert_eq!(tip(300.0, 1000.0), (300.0, -100.0), "one below");
    assert_eq!(corner((1.0, 1.0), &[]), None);
    assert_eq!(corner((1.0, 1.0), &SCREENS[1..]), None, "the first display is not known");
}

fn win(wid: u32, pid: i32, layer: i64, frame: Frame) -> CgWin {
    CgWin { title: String::new(), wid, pid, layer, alpha: 1.0, frame }
}

#[test]
fn the_arrow_stands_only_where_the_target_window_shows() {
    let f = [100.0, 100.0, 400.0, 300.0];
    let at = |x, y| At { pid: 7, wid: 1, window: f, sheet: None, point: (x, y), ended: Arc::default() };
    let on = |a: &At, w: &[CgWin]| stand(a, w, &SCREENS).map(|w| w.wid);
    let me = win(1, 7, 0, f);
    assert_eq!(on(&at(200.0, 200.0), &[me.clone()]), Some(1));
    assert_eq!(on(&at(200.0, 200.0), &[]), None, "in another space, hidden or minimized");
    assert_eq!(on(&at(99.0, 200.0), &[me.clone()]), None, "beside the window");
    assert_eq!(on(&at(500.0, 400.0), &[me.clone()]), None, "its edge is not in it");
    assert_eq!(on(&at(200.0, 200.0), &[win(1, 7, 0, [130.0, 100.0, 400.0, 300.0])]), None, "it moved");
    // another window over the point, over another place, under it, see-through, the menu bar or an overlay
    let over = [150.0, 150.0, 100.0, 100.0];
    assert_eq!(on(&at(200.0, 200.0), &[win(2, 9, 0, over), me.clone()]), None);
    assert_eq!(on(&at(200.0, 200.0), &[win(2, 9, 3, over), me.clone()]), None, "one that stays on top");
    assert_eq!(on(&at(400.0, 350.0), &[win(2, 9, 0, over), me.clone()]), Some(1));
    assert_eq!(on(&at(200.0, 200.0), &[me.clone(), win(2, 9, 0, over)]), Some(1));
    assert_eq!(on(&at(200.0, 200.0), &[CgWin { alpha: 0.0, ..win(2, 9, 0, over) }, me.clone()]), Some(1));
    assert_eq!(on(&at(200.0, 200.0), &[win(2, 9, 25, [0.0, 0.0, 1440.0, 900.0]), me.clone()]), Some(1));
    // a second window of the same app covers it too; a sheet counts only when the act is in it
    let sheet = win(3, 7, 0, over);
    assert_eq!(on(&at(200.0, 200.0), &[sheet.clone(), me.clone()]), None);
    let in_sheet = At { sheet: Some(over), ..at(200.0, 200.0) };
    assert_eq!(on(&in_sheet, &[sheet.clone(), me.clone()]), Some(3));
    assert_eq!(on(&in_sheet, &[win(3, 9, 0, over), me.clone()]), None, "another app's window at the same place");
    // a window that hangs over the edge of every display
    let far = At { window: [-300.0, 100.0, 400.0, 300.0], ..at(-50.0, 200.0) };
    assert_eq!(on(&far, &[win(1, 7, 0, far.window)]), None, "that point is on no display");
}

#[test]
fn the_point_is_the_middle_of_what_shows_of_the_control() {
    let w = [100.0, 100.0, 400.0, 300.0];
    assert_eq!(middle([10.0, 20.0, 100.0, 40.0], w), (160.0, 140.0), "a control counts from the window's corner");
    assert_eq!(middle([300.0, 0.0, 400.0, 40.0], w), (450.0, 120.0), "only its left part is in the window");
    let (x, y) = middle([500.0, 0.0, 50.0, 40.0], w);
    assert!(x >= 500.0 && y == 120.0, "one outside gets a point that is not in the window");
}

#[test]
fn only_the_arrows_own_window_is_left_out() {
    let f = [0.0, 0.0, 24.0, 24.0];
    let all = || vec![win(5, 7, 0, f), win(6, 7, 0, f), win(7, 9, 3, f)];
    let left = |n| without(all(), n).iter().map(|w| w.wid).collect::<Vec<_>>();
    assert_eq!(left(5), [6, 7], "by its number: another window of the same app stays");
    assert_eq!(left(0), [5, 6, 7], "there is no arrow yet");
}

#[test]
fn the_arrow_is_green_with_a_white_edge_on_nothing() {
    let tiff = image().TIFFRepresentation().unwrap();
    let rep = objc2_app_kit::NSBitmapImageRep::imageRepWithData(&tiff).unwrap();
    let scale = rep.pixelsWide() as f64 / SIDE;
    let at = |x: f64, y: f64| {
        let c = rep.colorAtX_y((x * scale) as isize, (y * scale) as isize).unwrap();
        [c.redComponent(), c.greenComponent(), c.blueComponent(), c.alphaComponent()]
    };
    let body = at(10.0, 10.0);
    assert!(body[3] > 0.99 && body[1] > body[0] + 0.2 && body[1] > body[2], "{body:?}");
    assert_eq!((at(22.0, 3.0)[3], at(3.0, 22.0)[3]), (0.0, 0.0), "nothing beside it");
    if let Ok(dir) = std::env::var("PRACTORUM_SHOTS") {
        std::fs::write(std::path::Path::new(&dir).join("arrow.tiff"), tiff.to_vec()).unwrap();
    }
}
