use cockpit_config::Config;
use cockpit_proto::{Area, Layout, SCREEN};

const SNAP: i32 = 5;
const MARGIN: i32 = 14;
const GAP: i32 = 8;
const HISTORY: usize = 200;
const SMALLEST: i32 = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub layout: Layout,
    pub config: Config,
}

pub struct History {
    settled: Document,
    changed_at: f64,
    undo: Vec<Document>,
    redo: Vec<Document>,
}

impl History {
    const MERGE_SECONDS: f64 = 0.7;

    pub fn new(document: Document) -> Self {
        Self { settled: document, changed_at: f64::MIN, undo: Vec::new(), redo: Vec::new() }
    }

    pub fn settle(&mut self, document: &Document, now: f64) {
        if *document == self.settled {
            return;
        }
        let previous = std::mem::replace(&mut self.settled, document.clone());
        if now - self.changed_at > Self::MERGE_SECONDS || self.undo.is_empty() {
            if self.undo.len() == HISTORY {
                self.undo.remove(0);
            }
            self.undo.push(previous);
        }
        self.redo.clear();
        self.changed_at = now;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> Option<Document> {
        let previous = self.undo.pop()?;
        self.redo.push(std::mem::replace(&mut self.settled, previous.clone()));
        self.changed_at = f64::MIN;
        Some(previous)
    }

    pub fn redo(&mut self) -> Option<Document> {
        let next = self.redo.pop()?;
        self.undo.push(std::mem::replace(&mut self.settled, next.clone()));
        self.changed_at = f64::MIN;
        Some(next)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Edges {
    pub const NONE: Self = Self { left: false, right: false, top: false, bottom: false };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    Off,
    Guides,
    Grid,
}

pub const GRID: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    SpreadAcross,
    SpreadDown,
    SameWidth,
    SameHeight,
}

pub fn bounds(areas: &[Area]) -> Option<Area> {
    let x = areas.iter().map(|area| area.x).min()?;
    let y = areas.iter().map(|area| area.y).min()?;
    let right = areas.iter().map(|area| area.x + area.w).max()?;
    let bottom = areas.iter().map(|area| area.y + area.h).max()?;
    Some(Area::new(x, y, right - x, bottom - y))
}

fn spread(areas: &mut [Area], span: fn(&mut Area) -> (&mut u16, u16)) {
    let mut order: Vec<_> = (0..areas.len()).collect();
    order.sort_by_key(|&index| *span(&mut areas[index]).0);
    let [first, .., last] = order[..] else { return };
    let start = i32::from(*span(&mut areas[first]).0);
    let (last_start, last_length) = span(&mut areas[last]);
    let whole = i32::from(*last_start) + i32::from(last_length) - start;
    let used: i32 = areas.iter_mut().map(|area| i32::from(span(area).1)).sum();
    let gaps = order.len() as i32 - 1;
    let mut before = 0;
    for (index, &position) in (0..).zip(&order) {
        let (place, length) = span(&mut areas[position]);
        *place = (start + before + (whole - used) * index / gaps).max(0) as u16;
        before += i32::from(length);
    }
}

pub fn arrange(areas: &mut [Area], how: Arrange) {
    let margin = MARGIN as u16;
    let screen = Area::new(margin, margin, SCREEN.0 - 2 * margin, SCREEN.1 - 2 * margin);
    let frame = if areas.len() == 1 { Some(screen) } else { bounds(areas) };
    let (Some(frame), Some(&model)) = (frame, areas.last()) else { return };
    match how {
        Arrange::SpreadAcross => return spread(areas, |area| (&mut area.x, area.w)),
        Arrange::SpreadDown => return spread(areas, |area| (&mut area.y, area.h)),
        _ => {}
    }
    let middle = |start: u16, length: u16, own: u16| (start + length / 2).saturating_sub(own / 2);
    for area in areas {
        match how {
            Arrange::Left => area.x = frame.x,
            Arrange::Center => area.x = middle(frame.x, frame.w, area.w),
            Arrange::Right => area.x = (frame.x + frame.w).saturating_sub(area.w),
            Arrange::Top => area.y = frame.y,
            Arrange::Middle => area.y = middle(frame.y, frame.h, area.h),
            Arrange::Bottom => area.y = (frame.y + frame.h).saturating_sub(area.h),
            Arrange::SameWidth => area.w = model.w,
            Arrange::SameHeight => area.h = model.h,
            Arrange::SpreadAcross | Arrange::SpreadDown => {}
        }
        *area = area.fitted();
    }
}

#[derive(Clone, Copy)]
struct Span {
    start: i32,
    length: i32,
}

fn grid_lines(limit: i32) -> (Vec<i32>, Vec<i32>) {
    let lines: Vec<_> = (0..=limit / GRID).map(|index| index * GRID).collect();
    (lines.clone(), lines)
}

fn lines(others: impl Iterator<Item = Span>, limit: i32) -> (Vec<i32>, Vec<i32>) {
    let (mut starts, mut ends) = (vec![0, MARGIN], vec![limit, limit - MARGIN]);
    for Span { start, length } in others {
        starts.extend([start, start + length + GAP]);
        ends.extend([start + length, start - GAP]);
    }
    (starts, ends)
}

fn nearest(value: i32, lines: &[i32]) -> Option<i32> {
    let delta = |line: &i32| (line - value).abs();
    lines.iter().copied().filter(|line| delta(line) <= SNAP).min_by_key(delta)
}

fn move_span(span: Span, by: i32, limit: i32, lines: Option<&(Vec<i32>, Vec<i32>)>) -> Span {
    let mut start = span.start + by;
    if let Some((starts, ends)) = lines {
        let from_start = nearest(start, starts).map(|line| line - start);
        let end = start + span.length;
        let from_end = nearest(end, ends).map(|line| line - end);
        let middle = start + span.length / 2;
        let from_middle = nearest(middle, &[limit / 2]).map(|line| line - middle);
        let best = [from_start, from_end, from_middle].into_iter().flatten().min_by_key(|d| d.abs());
        start += best.unwrap_or(0);
    }
    Span { start: start.clamp(0, limit - span.length), ..span }
}

fn resize_span(
    span: Span,
    by: i32,
    limit: i32,
    (first, last): (bool, bool),
    lines: Option<&(Vec<i32>, Vec<i32>)>,
) -> Span {
    let (mut start, mut end) = (span.start, span.start + span.length);
    if first {
        start += by;
        start = lines.and_then(|lines| nearest(start, &lines.0)).unwrap_or(start);
        start = start.clamp(0, end - SMALLEST);
    }
    if last {
        end += by;
        end = lines.and_then(|lines| nearest(end, &lines.1)).unwrap_or(end);
        end = end.clamp(start + SMALLEST, limit);
    }
    Span { start, length: end - start }
}

pub fn drag(area: Area, edges: Edges, by: (i32, i32), others: &[Area], snap: Snap) -> Area {
    let (width, height) = (i32::from(SCREEN.0), i32::from(SCREEN.1));
    let columns = |area: &Area| Span { start: area.x.into(), length: area.w.into() };
    let rows = |area: &Area| Span { start: area.y.into(), length: area.h.into() };
    let (x_lines, y_lines) = match snap {
        Snap::Off => (None, None),
        Snap::Grid => (Some(grid_lines(width)), Some(grid_lines(height))),
        Snap::Guides => (
            Some(lines(others.iter().map(columns), width)),
            Some(lines(others.iter().map(rows), height)),
        ),
    };
    let (x, y) = if edges == Edges::NONE {
        (
            move_span(columns(&area), by.0, width, x_lines.as_ref()),
            move_span(rows(&area), by.1, height, y_lines.as_ref()),
        )
    } else {
        let sides = ((edges.left, edges.right), (edges.top, edges.bottom));
        (
            resize_span(columns(&area), by.0, width, sides.0, x_lines.as_ref()),
            resize_span(rows(&area), by.1, height, sides.1, y_lines.as_ref()),
        )
    };
    Area::new(x.start as u16, y.start as u16, x.length as u16, y.length as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: Area = Area::new(100, 100, 100, 100);

    #[test]
    fn moving_snaps_to_margins_and_neighbours_and_stays_on_screen() {
        let moved = drag(SQUARE, Edges::NONE, (-83, 0), &[], Snap::Guides);
        assert_eq!((moved.x, moved.w), (14, 100));
        let neighbour = Area::new(300, 100, 100, 100);
        let moved = drag(SQUARE, Edges::NONE, (95, 0), &[neighbour], Snap::Guides);
        assert_eq!(moved.x + moved.w + 8, neighbour.x);
        assert_eq!(drag(SQUARE, Edges::NONE, (-83, 0), &[], Snap::Off).x, 17);
        let moved = drag(SQUARE, Edges::NONE, (9_000, -9_000), &[], Snap::Guides);
        assert_eq!((moved.x + moved.w, moved.y), (SCREEN.0, 0));
    }

    #[test]
    fn widgets_align_and_spread_evenly() {
        let mut areas = [(50, 10), (300, 60), (110, 200)].map(|(x, w)| Area::new(x, x, w, 20));
        arrange(&mut areas, Arrange::SpreadAcross);
        let [first, last, middle] = areas;
        assert_eq!((first.x, last.x + last.w), (50, 360));
        assert_eq!(middle.x - (first.x + first.w), last.x - (middle.x + middle.w));
        arrange(&mut areas, Arrange::Top);
        assert!(areas.iter().all(|area| area.y == 50));
        arrange(&mut areas, Arrange::SameWidth);
        assert!(areas.iter().all(|area| area.w == 200));
        let mut alone = [SQUARE];
        arrange(&mut alone, Arrange::Right);
        assert_eq!(alone[0].x + alone[0].w + 14, SCREEN.0);
        let moved = drag(SQUARE, Edges::NONE, (13, 0), &[], Snap::Grid);
        assert_eq!(moved.x, 110);
    }

    #[test]
    fn resizing_moves_only_the_dragged_edges() {
        let left = Edges { left: true, ..Edges::NONE };
        assert_eq!(drag(SQUARE, left, (30, 30), &[], Snap::Off), Area::new(130, 100, 70, 100));
        assert_eq!(drag(SQUARE, left, (500, 0), &[], Snap::Off), Area::new(180, 100, 20, 100));
        let corner = Edges { right: true, bottom: true, ..Edges::NONE };
        let grown = drag(SQUARE, corner, (9_000, 9_000), &[], Snap::Guides);
        assert_eq!((grown.x + grown.w, grown.y + grown.h), SCREEN);
    }

    #[test]
    fn undo_merges_quick_changes_and_redo_restores_them() {
        let start = Document { layout: Layout::classic(), config: Config::default() };
        let mut history = History::new(start.clone());
        let mut document = start.clone();
        for (radius, now) in [(1.0, 10.0), (2.0, 10.1), (3.0, 20.0)] {
            document.layout.theme.radius = radius;
            history.settle(&document, now);
        }
        assert_eq!(history.undo().unwrap().layout.theme.radius, 2.0);
        assert_eq!(history.undo().unwrap(), start);
        assert!(history.undo().is_none());
        assert_eq!(history.redo().unwrap().layout.theme.radius, 2.0);
        assert_eq!(history.redo().unwrap(), document);
        assert!(!history.can_redo());
    }
}
