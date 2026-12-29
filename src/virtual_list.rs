use std::ops::Range;

const OVERSCAN: usize = 2;

pub struct VirtualList {
    count: usize,
    row_height: f32,
    window: Range<usize>,
}

impl Default for VirtualList {
    fn default() -> Self {
        Self {
            count: 0,
            row_height: 48.0,
            window: 0..0,
        }
    }
}

impl VirtualList {
    pub fn configure(&mut self, count: usize, row_height: f32) -> bool {
        if self.count == count && self.row_height == row_height {
            return false;
        }
        self.count = count;
        self.row_height = row_height;
        self.window = 0..0;
        true
    }

    pub fn height(&self) -> f32 {
        self.count as f32 * self.row_height
    }

    fn range(&self, top: f32, bottom: f32) -> Range<usize> {
        if bottom <= 0.0 || top >= self.height() || bottom <= top {
            return 0..0;
        }
        let start = ((top / self.row_height).floor() as usize).min(self.count);
        let end = ((bottom / self.row_height).ceil() as usize).min(self.count);
        start..end
    }

    pub fn request(&self, top: f32, bottom: f32) -> Option<Range<usize>> {
        let visible = self.range(top, bottom);
        if visible.is_empty()
            || (!self.window.is_empty()
                && visible.start >= self.window.start
                && visible.end <= self.window.end)
        {
            return None;
        }
        Some(
            visible.start.saturating_sub(OVERSCAN)
                ..visible.end.saturating_add(OVERSCAN).min(self.count),
        )
    }

    pub fn commit(&mut self, rows: Range<usize>) {
        self.window = rows;
    }

    pub fn unbound(&self, top: f32, bottom: f32) -> impl Iterator<Item = (f32, f32)> {
        let height = self.row_height;
        self.range(top, bottom)
            .filter(|i| !self.window.contains(i))
            .map(move |i| (i as f32 * height, height))
    }

    pub fn visible(
        &self,
        top: f32,
        bottom: f32,
        capacity: usize,
    ) -> impl Iterator<Item = (usize, f32, f32)> {
        let visible = self.range(top, bottom);
        let first = visible.start.max(self.window.start);
        let end = if capacity == 0 {
            first
        } else {
            visible.end.min(self.window.end)
        };
        let height = self.row_height;
        (first..end).map(move |i| (i % capacity, i as f32 * height, height))
    }

    pub fn hit(&self, y: f32, capacity: usize) -> Option<(usize, f32, f32)> {
        if y < 0.0 || capacity == 0 {
            return None;
        }
        let i = (y / self.row_height) as usize;
        self.window
            .contains(&i)
            .then(|| (i % capacity, i as f32 * self.row_height, self.row_height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_to_far_rows_using_the_same_slots() {
        let mut list = VirtualList::default();
        list.configure(100_000, 32.0);
        let first = list.request(0.0, 96.0).unwrap();
        assert_eq!(first, 0..5);
        list.commit(first);
        assert_eq!(list.request(1.0, 97.0), None);
        let far = 32.0 * 99_995.0;
        let next = list.request(far, far + 96.0).unwrap();
        assert_eq!(next, 99_993..100_000);
        assert_eq!(list.visible(far, far + 96.0, 7).count(), 0);
        assert_eq!(list.hit(far + 32.0, 7), None);
        assert_eq!(list.unbound(far, far + 96.0).count(), 3);
        list.commit(next);
        let visible: Vec<_> = list.visible(far, far + 96.0, 7).collect();
        assert_eq!(
            visible,
            [
                (99_995 % 7, far, 32.0),
                (99_996 % 7, far + 32.0, 32.0),
                (99_997 % 7, far + 64.0, 32.0)
            ]
        );
        assert_eq!(list.hit(far + 32.0, 7), Some(visible[1]));
        list.configure(1, 32.0);
        let next = list.request(0.0, 96.0).unwrap();
        assert_eq!(next, 0..1);
        list.commit(next);
        assert_eq!(list.hit(32.0, 7), None);
    }
}
