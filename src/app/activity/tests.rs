use super::ring::{partner, Sign};
use super::*;

fn one(n: u64, kind: Kind, frac: Option<f32>, stand: Stand) -> Doing {
    Doing { key: Key::Busy(n), kind, glyph: "", title: String::new(), detail: String::new(), frac, stand, quiet: false, pause: true, stop: true }
}

/// The kinds of these, each half done and on its way.
fn going(kinds: &[Kind]) -> Vec<Doing> {
    kinds.iter().zip(1..).map(|(k, n)| one(n, *k, Some(0.5), Stand::Goes)).collect()
}

/// The kind of each piece with how many are in it, and the sign.
fn seen(list: &[Doing]) -> (Vec<(Kind, usize)>, Sign) {
    let (parts, sign) = ring(list, false, false);
    (parts.iter().map(|p| (p.kind, p.ids.len())).collect(), sign)
}

use Kind::{Downloads as D, Files as F, Other as O};

#[test]
fn up_to_three_have_a_piece_each_and_more_one_for_each_kind() {
    assert_eq!(seen(&[]), (vec![], Sign::Rest));
    assert_eq!(seen(&going(&[D])), (vec![(D, 1)], Sign::None));
    assert_eq!(seen(&going(&[D, F])), (vec![(F, 1), (D, 1)], Sign::None), "always in the same order");
    assert_eq!(seen(&going(&[O, D, F])), (vec![(F, 1), (D, 1), (O, 1)], Sign::None));
    assert_eq!(seen(&going(&[F, F, F])).0.len(), 3);
    assert_eq!(seen(&going(&[D, F, F, D])), (vec![(F, 2), (D, 2)], Sign::Number(4)));
    assert_eq!(seen(&going(&[F, D, O, F, D, O, F, D, F, F])), (vec![(F, 5), (D, 3), (O, 2)], Sign::Number(10)));
    assert_eq!(seen(&going(&[F; 120])), (vec![(F, 120)], Sign::Number(99)));
    // within a kind the older one first
    let (parts, _) = ring(&going(&[F, D, F]), false, false);
    assert_eq!(parts.iter().flat_map(|p| p.ids.clone()).collect::<Vec<_>>(), [Key::Busy(1), Key::Busy(3), Key::Busy(2)]);
}

#[test]
fn paused_ones_are_grey_and_dont_count() {
    let mut list = going(&[F, D]);
    list[1].stand = Stand::Paused;
    let (parts, sign) = ring(&list, false, false);
    assert_eq!((parts[0].stand, parts[1].stand, sign), (Stand::Goes, Stand::Paused, Sign::None));
    list[0].stand = Stand::Paused;
    assert_eq!(ring(&list, false, false).1, Sign::Paused);
    // of a kind only once all of it is
    let mut list = going(&[F, F, D, D, D]);
    list[0].stand = Stand::Paused;
    let (parts, sign) = ring(&list, false, false);
    assert_eq!((parts[0].stand, sign), (Stand::Goes, Sign::Number(4)));
    // what waits for its turn isn't in the ring at all
    list.iter_mut().for_each(|d| d.quiet = true);
    assert_eq!(seen(&list), (vec![], Sign::Rest));
}

#[test]
fn what_needs_somebody_comes_before_everything_else() {
    let mut list = going(&[F, D, F, F]);
    list[2].stand = Stand::Asks;
    let (parts, sign) = ring(&list, true, false);
    assert_eq!((parts[0].stand, parts[1].stand, sign), (Stand::Asks, Stand::Goes, Sign::Asks));
    list[2].stand = Stand::Goes;
    assert_eq!(ring(&list, true, true).1, Sign::Failed, "also while others go on");
    assert_eq!((ring(&[], true, true), ring(&[], false, true)), ((vec![], Sign::Failed), (vec![], Sign::Done)));
}

#[test]
fn an_unknown_size_goes_round_until_something_is_known() {
    let parts = |list: &[Doing]| ring(list, false, false).0.iter().map(|p| p.frac).collect::<Vec<_>>();
    assert_eq!(parts(&[one(1, F, None, Stand::Goes), one(2, F, Some(0.2), Stand::Goes)]), [None, Some(0.2)]);
    let mut four: Vec<Doing> = (1..5).map(|n| one(n, F, None, Stand::Goes)).collect();
    assert_eq!(parts(&four), [None]);
    four[0].frac = Some(1.0);
    assert_eq!(parts(&four), [Some(0.25)]);
    assert_eq!(parts(&[one(1, F, None, Stand::Paused)]), [Some(0.0)], "paused, it stands still");
}

#[test]
fn downloads_have_a_colour_far_from_the_accent() {
    for dark in [true, false] {
        let shade = |i: usize| if dark { ACCENTS[i].1 } else { ACCENTS[i].2 };
        for i in 0..ACCENTS.len() {
            let p = partner(shade(i), dark);
            assert!(p != shade(i) && [shade(0), shade(1), shade(2)].contains(&p), "{}", ACCENTS[i].0);
        }
        assert_eq!((partner(shade(0), dark), partner(shade(1), dark)), (shade(1), shade(2)));
        // one of Windows's own, a dark blue
        assert_ne!(partner(Color32::from_rgb(0x00, 0x50, 0xa0), dark), shade(0));
    }
}

#[test]
fn how_far_it_is_in_few_words() {
    let gb = 1u64 << 30;
    assert_eq!(words(7 * gb, 18 * gb, false, 410 << 20, Some(28)), "7.0 of 18.0 GB, 410 MB/s, 28 s left");
    assert_eq!(words(gb / 2, 18 * gb, false, 0, None), "512 MB of 18.0 GB");
    assert_eq!((words(0, 0, false, 0, None), words(5 << 20, 0, false, 0, None)), ("Finding out how much there is".into(), "5.0 MB so far".into()));
    assert_eq!(words(3, 12, true, 0, None), "3 of 12 files");
    assert_eq!([0, 55, 56, 100, 3569, 3600, 7500].map(left_words), ["1 s left", "55 s left", "1 min left", "2 min left", "59 min left", "1 h 0 min left", "2 h 5 min left"]);
}

#[test]
fn nothing_changes_places_under_the_pointer() {
    let keys = |a: &Activity| a.running.iter().map(|(d, over)| (d.key.clone(), *over)).collect::<Vec<_>>();
    let mut a = Activity { now: going(&[F, F, F]), ..Default::default() };
    a.arrange(false);
    a.now.remove(0);
    a.now[1].stand = Stand::Asks;
    a.now.push(one(9, D, None, Stand::Goes));
    a.arrange(true);
    assert_eq!(keys(&a), [(Key::Busy(1), true), (Key::Busy(2), false), (Key::Busy(3), false), (Key::Busy(9), false)]);
    a.arrange(false);
    assert_eq!(keys(&a), [(Key::Busy(3), false), (Key::Busy(2), false), (Key::Busy(9), false)], "what asks is on top, what's over is gone");
}

#[test]
fn a_transfer_is_the_same_one_in_the_history() {
    let e = |deed, from: &str, at| Entry { at, deed, count: 1, from: vec![from.into()], to: vec!["/to".into()], by: String::new() };
    let p = Past { at: 50_000, ..Past::new(End::Done, What::Deed(e(Deed::Copy, "/a", 50_000))) };
    assert!(p.is(&e(Deed::Copy, "/a", 49_900)));
    assert!(!p.is(&e(Deed::Copy, "/b", 49_900)) && !p.is(&e(Deed::Move, "/a", 49_900)) && !p.is(&e(Deed::Copy, "/a", 20_000)));
}

#[test]
fn what_was_taken_back_says_so_and_an_old_failure_goes_first() {
    let mut a = Activity::default();
    a.saw(Past { key: Some(Key::Own(4)), ..Past::new(End::Done, What::Other(F, "", "x copied".into())) });
    assert!(!a.failed);
    a.took_back(&Did::Transfer(4));
    assert!(a.saw[0].back && a.saw[0].title() == "x copied, taken back");
    for n in 0..60 {
        a.saw(Past { at: n, ..Past::new(End::Failed, What::Other(F, "", String::new())) });
    }
    assert!(a.failed && a.saw.len() == MOST_SEEN && a.saw[0].at == 10);
}
