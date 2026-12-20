//! The store of the parts the features provide a shell (`FeatureParts`) and
//! of what a shell is given for them (`Given`): one part of each type, a
//! second one or a missing one reported, never a silent replacement or a
//! silent `None`.

use std::rc::Rc;

use helmsmith_desktop_app::app::shell_state::{FeatureParts, Given};

#[derive(Clone, Debug, PartialEq)]
struct Count(u32);

#[derive(Clone, Debug, PartialEq)]
struct Name(&'static str);

#[test]
fn a_part_is_found_by_its_type() {
    let parts = FeatureParts::default();
    parts.provide(Count(1));
    parts.provide(Name("one"));
    assert_eq!(parts.get::<Count>(), Some(Count(1)));
    assert_eq!(parts.expect::<Name>(), Some(Name("one")));
    assert_eq!(parts.get::<u8>(), None, "no part of a type not provided");
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "the report is a debug_assert!")]
#[should_panic(expected = "a feature part provided twice")]
fn a_second_part_of_one_type_is_a_mistake() {
    let parts = FeatureParts::default();
    parts.provide(Count(1));
    parts.provide(Count(2));
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "the report is a debug_assert!")]
#[should_panic(expected = "a feature part no feature provided")]
fn a_part_expected_and_not_provided_is_a_mistake() {
    let parts = FeatureParts::default();
    let _ = parts.expect::<Count>();
}

/// In a release build the first part stays and a missing one is `None`.
#[test]
#[cfg_attr(debug_assertions, ignore = "a debug build panics at the report")]
fn in_a_release_build_the_first_part_stays() {
    let parts = FeatureParts::default();
    parts.provide(Count(1));
    parts.provide(Count(2));
    assert_eq!(parts.get::<Count>(), Some(Count(1)));
    assert_eq!(parts.expect::<Name>(), None);
}

#[test]
fn what_a_shell_is_given_is_found_by_its_type_and_replaced_or_removed() {
    let shared: Rc<dyn Fn() -> u32> = Rc::new(|| 7);
    let mut given = Given::default().with(Count(1)).with(shared);
    assert_eq!(given.get::<Count>(), Some(&Count(1)));
    assert_eq!(given.get::<Rc<dyn Fn() -> u32>>().map(|f| f()), Some(7));
    given.set(Count(2));
    assert_eq!(given.get::<Count>(), Some(&Count(2)), "set replaces");
    assert!(given.remove::<Count>());
    assert!(!given.remove::<Count>(), "removed once");
    assert_eq!(given.get::<Count>(), None);
}

#[test]
fn a_clone_of_what_is_given_keeps_its_own_map() {
    let given = Given::default().with(Count(1));
    let mut copy = given.clone();
    copy.set(Count(2));
    copy.set(Name("copy"));
    assert_eq!(given.get::<Count>(), Some(&Count(1)));
    assert_eq!(given.get::<Name>(), None);
    assert_eq!(copy.get::<Count>(), Some(&Count(2)));
}
