//! Undo and Redo for the automation editor.
//!
//! The editor doesn't log each kind of edit. Once a frame it hands the selected automation
//! to [`EditHistory::observe`], which keeps a copy of the last state it saw: when the
//! automation differs, the old copy becomes an undo step. So every way of changing it
//! (the step fields, the arrows, dragging, recording, "Use app open on phone", cutting out a
//! picture) can be undone without each one knowing about the history.

use adb_mirror::automation::Automation;
use eframe::egui;
use std::collections::HashMap;

/// Undo steps kept for each automation; the oldest go first.
const LIMIT: usize = 50;

#[derive(Default)]
pub struct EditHistory {
    stacks: HashMap<String, Stack>,
    /// The selected automation as it was after the last change seen.
    seen: Option<Automation>,
    /// The field (being typed in or dragged) that made the last change, while it still
    /// has the keyboard or the pointer. More changes from it join the same undo step.
    group: Option<egui::Id>,
}

#[derive(Default)]
struct Stack {
    undo: Vec<Automation>,
    redo: Vec<Automation>,
}

impl EditHistory {
    /// Notes a change to `current` since the last call. `group` is the field being typed in
    /// or dragged right now, if any: all its changes in a row make one undo step.
    /// Cheap when nothing changed: one comparison of a few small structs.
    pub fn observe(&mut self, current: &Automation, group: Option<egui::Id>) {
        let Some(seen) = self.seen.as_mut().filter(|s| s.id == current.id) else {
            // First look, or another automation was picked: nothing to compare with.
            self.seen = Some(current.clone());
            self.group = None;
            return;
        };
        if seen == current {
            if group != self.group {
                self.group = None;
            }
            return;
        }
        let previous = std::mem::replace(seen, current.clone());
        let stack = self.stacks.entry(current.id.clone()).or_default();
        if group.is_none() || group != self.group {
            stack.undo.push(previous);
            if stack.undo.len() > LIMIT {
                stack.undo.remove(0);
            }
        }
        stack.redo.clear();
        self.group = group;
    }

    pub fn can_undo(&self, id: &str) -> bool {
        self.stacks.get(id).is_some_and(|s| !s.undo.is_empty())
    }

    pub fn can_redo(&self, id: &str) -> bool {
        self.stacks.get(id).is_some_and(|s| !s.redo.is_empty())
    }

    /// Puts `current` back as it was before its last change. Returns true when it did.
    pub fn undo(&mut self, current: &mut Automation) -> bool {
        self.step(current, true)
    }

    /// Does again the last change undone. Returns true when it did.
    pub fn redo(&mut self, current: &mut Automation) -> bool {
        self.step(current, false)
    }

    fn step(&mut self, current: &mut Automation, back: bool) -> bool {
        let Some(stack) = self.stacks.get_mut(&current.id) else {
            return false;
        };
        let (from, to) = if back {
            (&mut stack.undo, &mut stack.redo)
        } else {
            (&mut stack.redo, &mut stack.undo)
        };
        let Some(state) = from.pop() else {
            return false;
        };
        to.push(std::mem::replace(current, state));
        self.seen = Some(current.clone());
        self.group = None;
        true
    }

    /// Drops the history of an automation that was deleted.
    pub fn forget(&mut self, id: &str) {
        self.stacks.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(name: &str) -> Automation {
        serde_json::from_value(serde_json::json!({ "id": "a", "name": name, "steps": [] })).unwrap()
    }

    #[test]
    fn each_change_is_one_step_and_typing_in_one_field_is_one() {
        let mut h = EditHistory::default();
        let field = Some(egui::Id::new("name"));
        let mut a = auto("A");
        h.observe(&a, None);
        a.name = "AB".into();
        h.observe(&a, field);
        a.name = "ABC".into();
        h.observe(&a, field);
        // Focus leaves the field, then a change from elsewhere.
        h.observe(&a, None);
        a.repeat = 3;
        h.observe(&a, None);
        assert!(h.undo(&mut a));
        assert_eq!((a.name.as_str(), a.repeat), ("ABC", 1));
        assert!(h.undo(&mut a));
        assert_eq!(a.name, "A", "the typing came back as one step");
        assert!(!h.undo(&mut a));
        assert!(h.redo(&mut a) && h.redo(&mut a));
        assert_eq!((a.name.as_str(), a.repeat), ("ABC", 3));
        assert!(!h.can_redo("a"));
    }

    #[test]
    fn clicking_into_a_field_then_typing_still_makes_a_step() {
        let mut h = EditHistory::default();
        let field = Some(egui::Id::new("name"));
        let mut a = auto("A");
        h.observe(&a, None);
        h.observe(&a, field); // focus only
        a.name = "AB".into();
        h.observe(&a, field);
        assert!(h.undo(&mut a));
        assert_eq!(a.name, "A");
    }

    #[test]
    fn a_new_change_clears_redo_and_history_is_bounded() {
        let mut h = EditHistory::default();
        let mut a = auto("A");
        h.observe(&a, None);
        for n in 0..(LIMIT + 10) {
            a.repeat = n as u32 + 2;
            h.observe(&a, None);
        }
        let mut undone = 0;
        while h.undo(&mut a) {
            undone += 1;
        }
        assert_eq!(undone, LIMIT);
        assert!(h.can_redo("a"));
        a.name = "B".into();
        h.observe(&a, None);
        assert!(!h.can_redo("a"));
    }

    #[test]
    fn switching_automations_starts_fresh_and_keeps_each_history() {
        let mut h = EditHistory::default();
        let mut a = auto("A");
        h.observe(&a, None);
        a.name = "A2".into();
        h.observe(&a, None);
        let mut b = auto("B");
        b.id = "b".into();
        h.observe(&b, None);
        assert!(!h.can_undo("b"));
        assert!(h.can_undo("a"));
        h.observe(&a, None);
        assert!(h.undo(&mut a));
        assert_eq!(a.name, "A");
    }
}
