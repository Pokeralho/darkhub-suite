//! Going back and forward over what was changed.
/// The most that is remembered.
const MOST: usize = 100;

#[derive(Clone, Debug)]
pub struct History<T> {
    past: Vec<T>,
    next: Vec<T>,
    pub now: T,
    /// The kind of the last change: the same one again in a row is one step (an arrow held down, the steps of one number).
    last: String,
}
impl<T: Clone + PartialEq> History<T> {
    pub fn new(now: T) -> Self {
        Self { past: vec![], next: vec![], now, last: String::new() }
    }
    /// `kind`: empty for a step of its own.
    pub fn put(&mut self, to: T, kind: &str) {
        if to == self.now {
            return;
        }
        let was = std::mem::replace(&mut self.now, to);
        if kind.is_empty() || kind != self.last || !self.next.is_empty() {
            self.past.push(was);
            if self.past.len() > MOST {
                self.past.remove(0);
            }
        }
        self.next.clear();
        self.last = kind.into();
    }
    /// The next change is a step of its own, whatever its kind.
    pub fn cut(&mut self) {
        self.last.clear();
    }
    pub fn undo(&mut self) -> bool {
        self.cut();
        let Some(was) = self.past.pop() else { return false };
        self.next.push(std::mem::replace(&mut self.now, was));
        true
    }
    pub fn redo(&mut self) -> bool {
        self.cut();
        let Some(to) = self.next.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, to));
        true
    }
    pub fn can(&self) -> [bool; 2] {
        [!self.past.is_empty(), !self.next.is_empty()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn back_and_forward() {
        let mut h = History::new(0);
        h.put(1, "");
        h.put(1, "");
        h.put(2, "arrow");
        h.put(3, "arrow");
        h.put(4, "other");
        assert_eq!(h.can(), [true, false]);
        assert!(h.undo() && h.now == 3 && h.undo() && h.now == 1 && h.undo() && h.now == 0 && !h.undo());
        assert!(h.redo() && h.redo() && h.now == 3);
        // something new ends what could be done again
        h.put(9, "arrow");
        assert!(!h.redo() && h.undo() && h.now == 3);
        for n in 10..400 {
            h.put(n, "");
        }
        let mut n = 0;
        while h.undo() {
            n += 1;
        }
        assert_eq!(n, MOST);
    }
}
