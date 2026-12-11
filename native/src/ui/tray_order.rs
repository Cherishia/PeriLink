use super::{rect, Action, BoxRect, Canvas, Transition};
use std::{collections::HashMap, time::Instant};

pub(super) struct Drag {
    pub view: usize,
    pub source: String,
    pub start_y: i32,
    pub grab: i32,
}

pub(super) struct Slot {
    pub id: String,
    pub top: i32,
    pub height: i32,
}

#[derive(Default)]
pub(super) struct Rows {
    pub slots: Vec<Slot>,
    pub viewport: Option<BoxRect>,
    pub scroll: i32,
    positions: HashMap<String, Transition>,
}

impl Rows {
    pub fn begin_frame(&mut self, slots: Vec<Slot>, viewport: BoxRect, scroll: i32) {
        self.positions
            .retain(|id, _| slots.iter().any(|slot| slot.id == *id));
        self.slots = slots;
        self.viewport = Some(viewport);
        self.scroll = scroll;
    }

    pub fn placement(&self, drag: &Drag, x: i32, y: i32) -> Option<(usize, usize, i32)> {
        let region = self.viewport?;
        if !region.contains(x, y) || (y - drag.start_y).abs() < 5 {
            return None;
        }
        let source = self.slots.iter().position(|slot| slot.id == drag.source)?;
        let ghost = (y - region.y - drag.grab + self.scroll)
            .clamp(self.scroll - 14, self.scroll + region.h - 30);
        let rest = self.slots.iter().filter(|slot| slot.id != drag.source);
        let index = rest.take_while(|slot| slot.top + 28 <= ghost + 28).count();
        Some((source, index, ghost))
    }

    pub fn place(&mut self, id: &str, initial: i32, goal: i32, animate: bool, now: Instant) -> i32 {
        if !animate {
            self.positions.remove(id);
            return goal;
        }
        let existing = self.positions.get(id);
        if existing.is_none_or(|motion| motion.destination() != f64::from(goal)) {
            let before = existing.map_or(f64::from(initial), |motion| motion.value(now));
            self.positions.insert(
                id.into(),
                Transition::new(before, f64::from(goal), now, 180),
            );
        }
        self.positions[id].value(now).round() as i32
    }

    pub fn release(&mut self, drag: &Drag, x: i32, y: i32, now: Instant) -> Option<(String, bool)> {
        let (source, index, ghost) = self.placement(drag, x, y)?;
        self.positions.insert(
            drag.source.clone(),
            Transition::new(f64::from(ghost), f64::from(ghost), now, 180),
        );
        (index != source).then(|| (self.slots[index].id.clone(), index > source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_row_counts_the_actual_centers_and_cancels_outside() {
        let mut rows = Rows::default();
        rows.begin_frame(
            [
                Slot {
                    id: "mouse".into(),
                    top: 0,
                    height: 62,
                },
                Slot {
                    id: "audio".into(),
                    top: 62,
                    height: 169,
                },
                Slot {
                    id: "keyboard".into(),
                    top: 231,
                    height: 62,
                },
            ]
            .into(),
            rect(16, 60, 400, 295),
            0,
        );
        let drag = Drag {
            view: 1,
            source: "mouse".into(),
            start_y: 87,
            grab: 27,
        };
        assert_eq!(rows.placement(&drag, 40, 120), Some((0, 0, 33)));
        assert_eq!(rows.placement(&drag, 40, 170), Some((0, 1, 83)));
        assert_eq!(
            rows.release(&drag, 40, 328, Instant::now()),
            Some(("keyboard".into(), true))
        );
        assert!(rows.release(&drag, 421, 328, Instant::now()).is_none());
    }
}

impl Drag {
    pub fn target<'a>(
        &self,
        hits: &'a [(BoxRect, Action)],
        x: i32,
        y: i32,
    ) -> Option<(&'a str, BoxRect, bool)> {
        if (y - self.start_y).abs() < 5 {
            return None;
        }
        let rows = || {
            hits.iter().filter_map(|(r, action)| match action {
                Action::TrayReorder(id, width) => Some((*r, id.as_str(), *width)),
                _ => None,
            })
        };
        let (first, _, width) = rows().next()?;
        let (last, _, _) = rows().last()?;
        if x < first.x - 12 || x >= first.x + width || y < first.y - 20 || y > last.y + last.h + 20
        {
            return None;
        }
        let (row, id, _) = rows().min_by_key(|(r, _, _)| (r.y + r.h / 2 - y).abs())?;
        (id != self.source).then_some((
            id,
            rect(
                row.x,
                if y < row.y + row.h / 2 {
                    row.y - 3
                } else {
                    row.y + row.h
                },
                width,
                3,
            ),
            y >= row.y + row.h / 2,
        ))
    }
}

pub(super) fn grip(c: &Canvas, r: BoxRect, active: bool) {
    let p = c.look;
    let hover = c.pointer.is_some_and(|(x, y)| r.contains(x, y));
    if active || hover {
        c.rounded(
            rect(r.x + 2, r.y + (r.h - 26) / 2, r.w - 4, 26),
            8,
            p.tint,
            None,
        );
    }
    for row in 0..3 {
        for column in 0..2 {
            c.rounded(
                rect(
                    r.x + r.w / 2 - 4 + column * 5,
                    r.y + r.h / 2 - 6 + row * 5,
                    2,
                    2,
                ),
                1,
                if active || hover { p.accent } else { p.muted },
                None,
            );
        }
    }
}
