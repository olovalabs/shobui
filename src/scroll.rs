use std::time::Instant;

use crate::Canvas;

#[derive(Clone, Copy)]
pub enum ScrollInput {
    Wheel(f32),
    Pixels { delta: f32, phase: ScrollPhase },
    Key(ScrollKey),
}

#[derive(Clone, Copy)]
pub enum ScrollPhase {
    Start,
    Move,
    End,
}

#[derive(Clone, Copy)]
pub enum ScrollKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

#[derive(Clone, Copy)]
pub struct ScrollOptions {
    pub smooth_wheel: bool,
    pub line_height: f32,
}

#[derive(Default)]
pub struct ScrollMotion {
    position: f32,
    glide: Option<Glide>,
}

struct Glide {
    from: f32,
    to: f32,
    start: Instant,
}

impl ScrollMotion {
    pub fn position(&self) -> f32 {
        self.position
    }

    pub fn moving(&self) -> bool {
        self.glide.is_some()
    }

    pub fn constrain(&mut self, max: f32) {
        self.position = self.position.min(max);
        if let Some(g) = &mut self.glide {
            g.from = g.from.min(max);
            g.to = g.to.min(max);
            if g.from == g.to {
                self.glide = None;
            }
        }
    }

    fn target(&self) -> f32 {
        self.glide.as_ref().map_or(self.position, |g| g.to)
    }

    fn destination(&self, input: ScrollInput, height: f32, max: f32, line: f32) -> f32 {
        let target = self.target();
        match input {
            ScrollInput::Wheel(lines) => target + lines * line,
            ScrollInput::Pixels { delta, .. } => self.position + delta,
            ScrollInput::Key(key) => match key {
                ScrollKey::Up => target - line,
                ScrollKey::Down => target + line,
                ScrollKey::PageUp => target - height * 0.85,
                ScrollKey::PageDown => target + height * 0.85,
                ScrollKey::Home => 0.0,
                ScrollKey::End => max,
            },
        }
        .clamp(0.0, max)
    }

    pub fn can_move(&self, input: ScrollInput, height: f32, max: f32, line: f32) -> bool {
        let base = if matches!(input, ScrollInput::Pixels { .. }) {
            self.position
        } else {
            self.target()
        };
        self.destination(input, height, max, line) != base
    }

    pub fn input(
        &mut self,
        input: ScrollInput,
        height: f32,
        max: f32,
        options: ScrollOptions,
        now: Instant,
    ) -> bool {
        if matches!(
            input,
            ScrollInput::Wheel(0.0) | ScrollInput::Pixels { delta: 0.0, .. }
        ) {
            return false;
        }
        let to = self.destination(input, height, max, options.line_height);
        let smooth = match input {
            ScrollInput::Wheel(_) => options.smooth_wheel,
            ScrollInput::Pixels { .. } => false,
            ScrollInput::Key(ScrollKey::Home | ScrollKey::End) => {
                (to - self.position).abs() <= height * 3.0
            }
            ScrollInput::Key(_) => true,
        };
        if !smooth {
            return self.jump(to, max);
        }
        if to == self.target() {
            return false;
        }
        self.glide = (to != self.position).then_some(Glide {
            from: self.position,
            to,
            start: now,
        });
        true
    }

    pub fn jump(&mut self, offset: f32, max: f32) -> bool {
        let offset = offset.clamp(0.0, max);
        let changed = self.glide.take().is_some() || self.position != offset;
        self.position = offset;
        changed
    }

    /// Returns true only while another frame is needed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some(g) = &self.glide {
            let t = now.saturating_duration_since(g.start).as_secs_f32() / 0.155;
            if t < 1.0 {
                self.position = g.from + (g.to - g.from) * (1.0 - (1.0 - t).powi(3));
                return true;
            }
            self.position = g.to;
            self.glide = None;
        }
        false
    }
}

pub struct Scrollbar {
    x: f32,
    top: f32,
    length: f32,
    thumb: f32,
    y: f32,
    max: f32,
}

impl Scrollbar {
    pub fn new([x, y, width, height]: [f32; 4], content: f32, position: f32) -> Option<Self> {
        let length = height - 12.0;
        let max = content - height;
        if max <= 0.0 || length <= 18.0 || width < 12.0 {
            return None;
        }
        let thumb = (length * height / content).clamp(16.0, length - 1.0);
        let top = y + 6.0;
        Some(Self {
            x: x + width - 8.0,
            top,
            length,
            thumb,
            y: top + (length - thumb) * (position / max).clamp(0.0, 1.0),
            max,
        })
    }

    pub fn paint(&self, canvas: &mut Canvas) {
        canvas.rounded_rect([self.x, self.y, 4.0, self.thumb], 2.0, [143, 169, 201, 190]);
    }

    pub fn grab(&self, [x, y]: [f32; 2]) -> Option<f32> {
        if x < self.x - 4.0 || x >= self.x + 8.0 || y < self.top || y >= self.top + self.length {
            return None;
        }
        Some(if y >= self.y && y <= self.y + self.thumb {
            y - self.y
        } else {
            self.thumb * 0.5
        })
    }

    pub fn offset(&self, y: f32, anchor: f32) -> f32 {
        (y - anchor - self.top) / (self.length - self.thumb) * self.max
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const OPTIONS: ScrollOptions = ScrollOptions {
        smooth_wheel: true,
        line_height: 40.0,
    };

    #[test]
    fn wheel_glides_accumulate_then_stop_and_touchpad_cancels_glide() {
        let mut scroll = ScrollMotion::default();
        let now = Instant::now();
        assert!(scroll.input(ScrollInput::Wheel(1.0), 100.0, 1000.0, OPTIONS, now));
        let next = now + Duration::from_millis(20);
        assert!(scroll.tick(next));
        assert!((0.0..40.0).contains(&scroll.position()));
        assert!(scroll.input(ScrollInput::Wheel(1.0), 100.0, 1000.0, OPTIONS, next));
        assert!(!scroll.tick(next + Duration::from_millis(156)));
        assert_eq!(scroll.position(), 80.0);
        scroll.input(ScrollInput::Wheel(1.0), 100.0, 1000.0, OPTIONS, next);
        scroll.input(
            ScrollInput::Pixels {
                delta: -5.5,
                phase: ScrollPhase::Move,
            },
            100.0,
            1000.0,
            OPTIONS,
            next,
        );
        assert_eq!(scroll.position(), 74.5);
        assert!(!scroll.moving());
    }

    #[test]
    fn long_end_jump_and_drag_respect_content_bounds() {
        let mut scroll = ScrollMotion::default();
        let now = Instant::now();
        scroll.input(
            ScrollInput::Key(ScrollKey::End),
            100.0,
            1000.0,
            OPTIONS,
            now,
        );
        assert_eq!(scroll.position(), 1000.0);
        assert!(!scroll.moving());
        let bar = Scrollbar::new([0.0, 0.0, 300.0, 100.0], 1100.0, scroll.position()).unwrap();
        assert!(bar.grab([260.0, 90.0]).is_none());
        let anchor = bar.grab([292.0, 90.0]).unwrap();
        scroll.jump(bar.offset(-100.0, anchor), 1000.0);
        assert_eq!(scroll.position(), 0.0);
        assert!(Scrollbar::new([0.0, 0.0, 300.0, 100.0], 100.0, 0.0).is_none());
    }
}
