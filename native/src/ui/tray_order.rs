use super::{rect, Action, BoxRect, Canvas};

pub(super) struct Drag {
    pub view: usize,
    pub source: String,
    pub start_y: i32,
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
