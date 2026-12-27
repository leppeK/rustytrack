use super::*;

fn tir4_record(vline: u32, hstart: u32, hstop: u32) -> [u8; 4] {
    let bit = |v: u32, at: u32, flag: u8| if v & at != 0 { flag } else { 0 };
    let rest = bit(vline, 0x100, 0x20)
        | bit(hstart, 0x100, 0x80)
        | bit(hstart, 0x200, 0x10)
        | bit(hstop, 0x100, 0x40)
        | bit(hstop, 0x200, 0x08);
    [vline as u8, hstart as u8, hstop as u8, rest]
}

fn tir5_record(hstart: u32, vline: u32, points: u32, sum_x: u32, sum: u32) -> [u8; 8] {
    [
        (hstart >> 2) as u8,
        ((hstart << 6) as u8) | ((vline >> 3) as u8 & 0x3F),
        ((vline << 5) as u8) | (points >> 5) as u8,
        ((points << 3) as u8) | (sum_x >> 17) as u8,
        (sum_x >> 9) as u8,
        (sum_x >> 1) as u8,
        ((sum_x << 7) as u8) | (sum >> 8) as u8,
        sum as u8,
    ]
}

fn tir5_packet(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![1, 0x10, kind, 1 ^ 0x10 ^ kind ^ 0xAA];
    p.extend_from_slice(payload);
    p.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    p
}

fn tir4_message(records: &[[u8; 4]]) -> Vec<u8> {
    let mut p = vec![2 + 4 * records.len() as u8, 0x1c];
    p.extend(records.iter().flatten());
    p
}

fn parser(model: Model) -> Parser {
    Parser::new(Geometry::new(model))
}

#[test]
fn record_fields_round_trip() {
    let s = Stripe::tir4(tir4_record(0x123, 0x2fe, 0x301)).unwrap();
    assert_eq!(
        (s.vline, s.hstart, s.hstop, s.points),
        (0x123, 0x2fe, 0x301, 4)
    );
    assert_eq!((s.sum, s.sum_x), (4, 6));
    let s = Stripe::tir5(tir5_record(601, 455, 33, 0x1_2345, 0x1234)).unwrap();
    assert_eq!((s.hstart, s.vline, s.points), (601, 455, 33));
    assert_eq!((s.sum_x, s.sum, s.hstop), (0x1_2345, 0x1234, 633));
}

#[test]
fn tir5_binary_frame() {
    let mut payload = Vec::new();
    // A 4x2 square, then a larger 6x3 one.
    for y in [20, 21] {
        payload.extend(tir4_record(y, 100, 103));
    }
    for y in [200, 201, 202] {
        payload.extend(tir4_record(y, 400, 405));
    }
    let mut p = parser(Model::Tir5);
    assert!(p.feed(&tir5_packet(0, &payload)));
    let pts = p.points();
    assert_eq!(pts.len(), 2);
    assert_eq!((pts[0].x, pts[0].y, pts[0].weight), (402.5, 201.0, 18.0));
    assert_eq!((pts[1].x, pts[1].y, pts[1].weight), (101.5, 20.5, 8.0));
}

#[test]
fn tir5_grayscale_centroid_is_intensity_weighted() {
    // Offsets 0..=3 with weights 10,10,10,70: sum 100, sum_x 240.
    let payload = tir5_record(300, 100, 4, 240, 100);
    let mut p = parser(Model::Tir5);
    assert!(p.feed(&tir5_packet(5, &payload)));
    assert_eq!((p.points()[0].x, p.points()[0].y), (302.4, 100.0));
}

#[test]
fn bad_tir5_packets_are_rejected() {
    let mut p = parser(Model::Tir5);
    let mut bad = tir5_packet(0, &tir4_record(1, 2, 9));
    bad[3] ^= 1;
    assert!(!p.feed(&bad));
    let mut short = tir5_packet(0, &tir4_record(1, 2, 9));
    short.push(0);
    assert!(!p.feed(&short));
    for n in 0..12 {
        assert!(!p.feed(&tir5_packet(0, &tir4_record(1, 2, 9))[..n]));
    }
}

#[test]
fn empty_tir5_frame_clears_points() {
    let mut p = parser(Model::Tir5V3);
    assert!(p.feed(&tir5_packet(0, &tir4_record(1, 2, 9))));
    assert_eq!(p.points().len(), 1);
    assert!(p.feed(&tir5_packet(0, &[])));
    assert!(p.points().is_empty());
}

#[test]
fn tir4_frame_spans_transfers_and_halves_x() {
    let mut p = parser(Model::Tir4);
    assert!(!p.feed(&tir4_message(&[tir4_record(50, 600, 607)])));
    let second = tir4_message(&[tir4_record(51, 600, 607), [0; 4]]);
    assert!(p.feed(&second));
    let pt = p.points()[0];
    assert_eq!((pt.x, pt.y, pt.weight), (301.75, 50.5, 16.0));
}

#[test]
fn tir4_line_going_backwards_ends_the_frame() {
    let mut p = parser(Model::Tir4);
    assert!(p.feed(&tir4_message(&[
        tir4_record(90, 10, 17),
        tir4_record(30, 10, 17)
    ])));
    assert_eq!(p.points()[0].y, 90.0);
}

#[test]
fn skips_status_replies_and_garbage() {
    let mut p = parser(Model::Tir4);
    let mut data = vec![7, 0x20, 0, 1, 0, 0, 2];
    data.extend(tir4_message(&[tir4_record(5, 10, 17), [0; 4]]));
    assert!(p.feed(&data));
    assert_eq!(p.points().len(), 1);
    for junk in [&[0u8, 0x1c][..], &[0, 0x20], &[9, 0x99, 1], &[200, 0x1c, 1]] {
        assert!(!p.feed(junk));
    }
}

#[test]
fn branches_merge_and_filters_apply() {
    let mut payload = Vec::new();
    // U shape: two arms joined on the third line.
    for r in [
        (10, 10, 11),
        (10, 20, 21),
        (11, 10, 11),
        (11, 20, 21),
        (12, 10, 21),
        (100, 5, 6),   // below min_points
        (500, 10, 20), // off sensor
    ] {
        payload.extend(tir4_record(r.0, r.1, r.2));
    }
    let mut p = parser(Model::Tir5);
    p.feed(&tir5_packet(0, &payload));
    assert_eq!(p.points().len(), 1);
    assert_eq!(p.points()[0].weight, 20.0);
    assert_eq!(p.points()[0].x, 15.5);
}

#[test]
fn mirror_flips_x() {
    let mut p = Parser::new(Geometry {
        mirror_x: true,
        ..Geometry::new(Model::Tir5)
    });
    p.feed(&tir5_packet(0, &tir4_record(10, 0, 4)));
    assert_eq!(p.points()[0].x, 637.0);
}
