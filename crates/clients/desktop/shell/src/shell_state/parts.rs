//! What a shell holds for its features without naming them: the states the
//! features make, each by its type ([`FeatureParts`]), and what the shell
//! is given for them when it is made ([`Given`]). A feature reads its own
//! through an accessor of its own; the shell never downcasts a part.

use std::any::{type_name, Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The parts the features provide a shell, one of each type: their states,
/// made as the shell is. A second part of one type is a mistake, as is
/// expecting one no feature provided: each is an error log and a
/// `debug_assert!`, never a silent replacement or a silent `None`.
#[derive(Default)]
pub struct FeatureParts {
    parts: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
}

impl FeatureParts {
    /// Keeps `part` as the one of its type. A part of that type already
    /// kept stays, and the mistake is reported.
    pub fn provide<T: Clone + 'static>(&self, part: T) {
        let mut parts = self.parts.borrow_mut();
        if parts.contains_key(&TypeId::of::<T>()) {
            tracing::error!(part = type_name::<T>(), "a feature part provided twice");
            debug_assert!(false, "a feature part provided twice: {}", type_name::<T>());
            return;
        }
        parts.insert(TypeId::of::<T>(), Rc::new(part));
    }

    /// The part of type `T`, when one was provided.
    pub fn get<T: Clone + 'static>(&self) -> Option<T> {
        self.parts
            .borrow()
            .get(&TypeId::of::<T>())
            .and_then(|part| part.downcast_ref::<T>())
            .cloned()
    }

    /// The part of type `T`, which a feature must have provided: when none
    /// was, the mistake is reported and the answer is `None`.
    pub fn expect<T: Clone + 'static>(&self) -> Option<T> {
        let part = self.get::<T>();
        if part.is_none() {
            tracing::error!(
                part = type_name::<T>(),
                "a feature part no feature provided"
            );
            debug_assert!(
                false,
                "a feature part no feature provided: {}",
                type_name::<T>()
            );
        }
        part
    }
}

/// Given to a shell whose process does not hold the app home's lock (a
/// second app process on the same home): the features keep their own files
/// in memory only, so that two processes never write the same file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeNotHeld;

/// What a shell is given for its features when it is made, each by its
/// type: the commands that stand in for the daemon link's, and what a
/// feature needs of the app. A clone shares the values, not the map: what is
/// set or removed on one is not seen by the other.
#[derive(Clone, Default)]
pub struct Given {
    parts: HashMap<TypeId, Rc<dyn Any>>,
}

impl Given {
    /// `self` with `part` as the one of its type, in place of any before.
    #[must_use]
    pub fn with<T: 'static>(mut self, part: T) -> Self {
        self.set(part);
        self
    }

    /// Keeps `part` as the one of its type, in place of any before.
    pub fn set<T: 'static>(&mut self, part: T) {
        self.parts.insert(TypeId::of::<T>(), Rc::new(part));
    }

    /// The part of type `T`, when one was given.
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.parts
            .get(&TypeId::of::<T>())
            .and_then(|part| part.downcast_ref::<T>())
    }

    /// Forgets the part of type `T`; whether there was one.
    pub fn remove<T: 'static>(&mut self) -> bool {
        self.parts.remove(&TypeId::of::<T>()).is_some()
    }
}
