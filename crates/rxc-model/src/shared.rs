// SPDX-License-Identifier: MIT
//! Parts of a document that copies of it have in common.
//!
//! The undo history keeps a whole [`crate::Doc`] per step. Its objects, the elements of
//! each object, libraries, fonts and image bytes are [`Shared`]: a copy of the document
//! only counts one more user of each, and the first change to one of them makes a copy of
//! that one alone.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// A value that is copied when it is changed while something else uses it too.
#[derive(Debug, Default)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub fn new(v: T) -> Shared<T> {
        Shared(Arc::new(v))
    }

    /// Whether both are one value in memory (they are equal then; the reverse need not
    /// hold).
    pub fn same(a: &Shared<T>, b: &Shared<T>) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
}

impl<T: Clone> Shared<T> {
    /// The value itself, copied if something else uses it too.
    pub fn into_inner(self) -> T {
        Arc::unwrap_or_clone(self.0)
    }
}

impl<T: PartialEq> Shared<T> {
    /// Use `old`'s value in place of an equal one of its own.
    pub fn reuse(&mut self, old: &Shared<T>) {
        if !Shared::same(self, old) && *self.0 == *old.0 {
            self.0 = old.0.clone();
        }
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T> From<T> for Shared<T> {
    fn from(v: T) -> Self {
        Shared::new(v)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, o: &Self) -> bool {
        Shared::same(self, o) || *self.0 == *o.0
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_copies_only_what_is_used_elsewhere() {
        let mut a = Shared::new(vec![1, 2]);
        let old = a.clone();
        assert!(Shared::same(&a, &old));
        a.push(3);
        assert_eq!((a.len(), old.len()), (3, 2));
        // nothing else uses it now: changed in place
        let at = a.as_ptr();
        if let Some(x) = a.first_mut() {
            *x = 9;
        }
        assert_eq!(at, a.as_ptr());
    }

    #[test]
    fn an_equal_value_is_reused() {
        let old = Shared::new(vec![1, 2]);
        let mut a = Shared::new(vec![1, 2]);
        assert!(a == old && !Shared::same(&a, &old));
        a.reuse(&old);
        assert!(Shared::same(&a, &old));
        a.push(3);
        a.reuse(&old);
        assert_eq!(a.len(), 3);
    }
}
