//! One continuous list for the pages outside the song browser.
use super::*;

/// Keep a drag tied to the rows that were available when it started.
/// A network response must not move a stationary pointer to another result.
#[derive(Clone, Copy)]
pub(in crate::app) struct Grip {
    gap: f32,
    first: f32,
    span: f32,
}
impl Grip {
    pub(super) fn begin(y: f32, top: f32, max: f32, start: f32, height: f32) -> Self {
        let gap = start + 25. + (height - 50.) * top / max - y;
        Self {
            gap: if gap.abs() < 25. { gap } else { 0. },
            first: 0.,
            span: max,
        }
    }
    pub(super) fn position(self, y: f32, start: f32, height: f32) -> f32 {
        let at = (y + self.gap - start - 25.) / (height - 50.).max(1.);
        self.first + at.clamp(0., 1.) * self.span
    }
    pub(super) fn fraction(self, top: f32) -> f32 {
        ((top - self.first) / self.span).clamp(0., 1.)
    }
}

/// How far a list moves in one frame. Without the stick it settles on a whole row.
pub(super) fn stick_move(top: f32, axis: f32, dt: f32) -> f32 {
    let strength = ((axis.abs() - 0.22) / 0.78).clamp(0., 1.);
    if strength > 0. {
        let speed = 1.5 + 12. * strength * strength + 18.5 * strength.powi(3);
        -axis.signum() * dt.min(0.06) * speed
    } else {
        (top.round() - top) * (1. - (-22. * dt).exp())
    }
}

/// Rows follow the stick, the wheel and the bar, then settle on a whole row.
#[derive(Default)]
pub(in crate::app) struct Scroll {
    pub(in crate::app) top: f32,
    pub(in crate::app) drag: Option<(usize, Grip)>,
    pub(in crate::app) shown: usize,
    max: f32,
    start: f32,
    step: f32,
    reveal: Option<usize>,
}
impl Scroll {
    /// Fit the list to its rows before drawing. Returns the rows in view.
    pub(in crate::app) fn fit(
        &mut self,
        count: usize,
        shown: usize,
        start: f32,
        step: f32,
    ) -> std::ops::Range<usize> {
        self.max = count.saturating_sub(shown) as f32;
        if !self.moves() {
            self.drag = None;
        }
        (self.shown, self.start, self.step) = (shown, start, step);
        if let Some(row) = self.reveal.take() {
            self.top = row.saturating_sub(shown / 2) as f32;
        }
        self.top = self.top.min(self.max);
        let first = self.top as usize;
        first..(first + shown + 1).min(count)
    }
    pub(in crate::app) fn reset(&mut self) {
        self.top = 0.;
        self.drag = None;
        self.reveal = None;
    }
    /// Open the list with a row near its middle.
    pub(in crate::app) fn reveal(&mut self, row: usize) {
        self.reset();
        self.reveal = Some(row);
    }
    pub(in crate::app) fn moves(&self) -> bool {
        self.max > 0.
    }
    fn end(&self) -> f32 {
        self.start + self.step * self.shown as f32
    }
    pub(in crate::app) fn over(&self, (x, y): (f32, f32)) -> bool {
        (32. ..1180.).contains(&x) && self.spans(y)
    }
    pub(in crate::app) fn spans(&self, y: f32) -> bool {
        (self.start..self.end()).contains(&y)
    }
    /// The top edge of a row, then the top and height of the part in view.
    pub(in crate::app) fn row(&self, i: usize, h: f32) -> Option<[f32; 3]> {
        let y = self.start + (i as f32 - self.top) * self.step;
        let high = y.max(self.start);
        let height = (y + h).min(self.end()) - high;
        (height >= 6.).then_some([y, high, height])
    }
    /// The part of a picture in view, from 0 at its top to 1 at its bottom.
    pub(in crate::app) fn window(&self, y: f32, h: f32) -> [f32; 2] {
        [
            ((self.start - y) / h).max(0.),
            ((self.end() - y) / h).min(1.),
        ]
    }
    /// Draw the contents of a row, cut at the edges of the list.
    pub(in crate::app) fn clip(
        &self,
        d: &mut Draw,
        y: f32,
        h: f32,
        contents: impl FnOnce(&mut Draw),
    ) {
        if y >= self.start && y + h <= self.end() {
            contents(d);
        } else {
            d.band(self.start, self.end(), contents);
        }
    }
    pub(in crate::app) fn bar(&self, d: &mut Draw, b: &mut Button<'_>) {
        self.bar_at(d, b, 1132., Action::Rail);
    }
    pub(in crate::app) fn bar_at(
        &self,
        d: &mut Draw,
        b: &mut Button<'_>,
        x: f32,
        rail: fn(f32) -> Action,
    ) {
        if self.moves() {
            b(
                d,
                x,
                self.start,
                44.,
                self.end() - self.start,
                "",
                self.drag.is_some(),
                rail(
                    self.drag
                        .map_or(self.top / self.max, |(_, grip)| grip.fraction(self.top)),
                ),
            );
        }
    }
    pub(in crate::app) fn advance(&mut self, axis: f32, dt: f32, rows: i32) {
        let delta = stick_move(self.top, axis, dt.min(0.06));
        self.top = (self.top + delta + rows as f32).clamp(0., self.max);
    }
    pub(in crate::app) fn begin_drag(&mut self, hand: usize, y: f32) {
        if self.moves() {
            let grip = Grip::begin(y, self.top, self.max, self.start, self.end() - self.start);
            self.drag = Some((hand, grip));
            self.drag_to(y);
        }
    }
    pub(in crate::app) fn drag_to(&mut self, y: f32) {
        if let Some((_, grip)) = self.drag {
            self.top = grip
                .position(y, self.start, self.end() - self.start)
                .min(self.max);
        }
    }
    pub(in crate::app) fn end_drag(&mut self) {
        self.drag = None;
        self.top = self.top.round();
    }
}

#[test]
fn loading_scores_during_a_drag_keeps_the_same_rows_under_the_hand() {
    let mut list = Scroll::default();
    list.fit(20, 10, 140., 50.);
    list.begin_drag(0, 390.);
    assert_eq!(list.top, 5.);
    list.fit(30, 10, 140., 50.);
    list.drag_to(390.);
    assert_eq!(list.top, 5.);
    list.drag_to(615.);
    assert_eq!(list.top, 10.);
    list.end_drag();
    list.begin_drag(0, 615.);
    assert_eq!(list.top, 20.);
    list.fit(3, 10, 140., 50.);
    assert!(list.drag.is_none());
}

#[test]
fn lists_open_scroll_and_drag_within_their_rows() {
    let mut list = Scroll::default();
    list.reveal(10);
    // Input can arrive before the page is first drawn.
    list.advance(0., 0.01, 0);
    assert_eq!(list.fit(20, 6, 200., 60.), 7..14);
    assert_eq!(list.row(7, 57.), Some([200., 200., 57.]));
    assert_eq!(list.row(13, 57.), None);
    list.top = 7.5;
    assert_eq!(list.fit(20, 6, 200., 60.), 7..14);
    assert_eq!(list.row(7, 57.), Some([170., 200., 27.]));
    assert_eq!(list.window(170., 60.), [0.5, 1.]);
    list.advance(-1., 0.01, 0);
    assert!(list.top > 7.5);
    list.advance(0., 0.01, 99);
    assert_eq!(list.top, 14.);
    list.begin_drag(1, 225.);
    assert_eq!(list.top, 0.);
    list.drag_to(380.);
    list.end_drag();
    assert!(list.top == 7. && list.drag.is_none());
    // A shorter list keeps its last rows in view.
    assert_eq!(list.fit(8, 6, 200., 60.), 2..8);
    assert_eq!(list.fit(3, 6, 200., 60.), 0..3);
    list.begin_drag(0, 300.);
    assert!(!list.moves() && list.drag.is_none());
}
