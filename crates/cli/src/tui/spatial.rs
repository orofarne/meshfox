//! A compact terminal projection of positioned siblings. Authored pixel gaps
//! reserve room for node bodies in the browser; here the bodies live in the
//! Document pane, so only relative columns and rows survive.

use std::collections::{HashMap, HashSet};

use meshfox_core::Canvas;
use ratatui::layout::Rect;

use super::app::App;

#[derive(Clone)]
pub(super) struct MapNode {
    pub id: String,
    pub title: String,
    pub rect: Rect,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Viewport {
    pub first_col: usize,
    pub first_row: usize,
}

pub(super) struct Projection {
    pub visible: Vec<MapNode>,
    pub all: Vec<MapNode>,
    pub viewport: Viewport,
    pub virtual_area: Rect,
    pub offset_x: usize,
    pub offset_y: usize,
}

/// A `group` that is the document's root is a free board: the tree already
/// shows the root expanded, so its positioned members are always the map and
/// there is no folded state to return to.
pub(super) fn is_board_root(app: &App, id: &str) -> bool {
    app.display_canvas
        .node(id)
        .is_some_and(|n| n.parent.is_none() && n.node_type == meshfox_core::NodeType::Group)
}

/// The spatial projection replaces the tree's rows while a parent with
/// positioned direct children (or one of those children) is selected. The
/// parent's type is irrelevant: ordinary text nodes can own spatial graphs.
/// Disclosure still uses the tree; arrow keys and hjkl visit nearby cards.
pub(super) fn active_spatial_parent(app: &App) -> Option<String> {
    let row = app.rows.get(app.selected)?;
    if row.reference.is_some() {
        return None;
    }
    let node = app.display_canvas.node(&row.node_id)?;
    for candidate in [Some(&node.id), node.parent.as_ref()].into_iter().flatten() {
        if !app.expanded.contains(candidate) && !is_board_root(app, candidate) {
            continue;
        }
        let children = app.display_canvas.children(candidate);
        // A lone card is no map of its own, but inside a frame drawn in depth
        // mode it still belongs to one: keep the map (and `d`) reachable there.
        let in_frame = map_root(&app.display_canvas, candidate) != *candidate;
        let least = if in_frame { 1 } else { 2 };
        if children.len() >= least && children.iter().all(|n| n.x.is_some() && n.y.is_some()) {
            return Some(candidate.clone());
        }
    }
    None
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Up,
    Down,
    Left,
    Right,
}

fn compact_grid(children: &[&meshfox_core::Node]) -> (Vec<(usize, usize)>, usize, usize) {
    if children.is_empty() {
        return (Vec::new(), 0, 0);
    }
    let min_x = children
        .iter()
        .filter_map(|n| n.x)
        .fold(f64::INFINITY, f64::min);
    let min_y = children
        .iter()
        .filter_map(|n| n.y)
        .fold(f64::INFINITY, f64::min);
    let mut widths: Vec<f64> = children.iter().filter_map(|n| n.width).collect();
    widths.sort_by(f64::total_cmp);
    let x_unit = widths
        .get(widths.len() / 2)
        .copied()
        .unwrap_or(240.0)
        .clamp(80.0, 500.0)
        + 40.0;
    let mut heights: Vec<f64> = children.iter().filter_map(|n| n.height).collect();
    heights.sort_by(f64::total_cmp);
    let y_unit = heights
        .get(heights.len() / 2)
        .copied()
        .unwrap_or(100.0)
        .clamp(40.0, 300.0)
        + 40.0;
    let raw: Vec<(i32, i32)> = children
        .iter()
        .map(|n| {
            (
                ((n.x.unwrap_or(min_x) - min_x) / x_unit).round() as i32,
                ((n.y.unwrap_or(min_y) - min_y) / y_unit).round() as i32,
            )
        })
        .collect();
    let mut cols: Vec<i32> = raw.iter().map(|&(x, _)| x).collect();
    cols.sort_unstable();
    cols.dedup();
    let mut rows: Vec<i32> = raw.iter().map(|&(_, y)| y).collect();
    rows.sort_unstable();
    rows.dedup();
    let cells = raw
        .into_iter()
        .map(|(x, y)| {
            (
                cols.binary_search(&x).expect("projected column exists"),
                rows.binary_search(&y).expect("projected row exists"),
            )
        })
        .collect();
    (cells, cols.len(), rows.len())
}

/// Navigate by the compact grid seen on screen, not the original pixel
/// coordinates. Horizontal movement stays in the same visible row; vertical
/// movement prefers a column but can reach a staggered row diagonally.
pub(super) fn neighbor(
    canvas: &Canvas,
    parent_id: &str,
    current_id: &str,
    direction: Direction,
) -> Option<String> {
    let children = canvas.children(parent_id);
    let (compact, _, _) = compact_grid(&children);
    if current_id == parent_id {
        let reverse = matches!(direction, Direction::Up | Direction::Left);
        return compact
            .iter()
            .enumerate()
            .min_by(|(_, &(ax, ay)), (_, &(bx, by))| {
                let order = ay.cmp(&by).then_with(|| ax.cmp(&bx));
                if reverse {
                    order.reverse()
                } else {
                    order
                }
            })
            .map(|(i, _)| children[i].id.clone());
    }
    let current_index = children.iter().position(|n| n.id == current_id)?;
    let (cx, cy) = compact[current_index];
    compact
        .iter()
        .enumerate()
        .filter_map(|(i, &(x, y))| {
            if i == current_index {
                return None;
            }
            let (dx, dy) = (x as i32 - cx as i32, y as i32 - cy as i32);
            let (primary, secondary) = match direction {
                Direction::Up => (-dy, dx.abs()),
                Direction::Down => (dy, dx.abs()),
                Direction::Left if dy == 0 => (-dx, 0),
                Direction::Right if dy == 0 => (dx, 0),
                Direction::Left | Direction::Right => return None,
            };
            (primary > 0).then_some((i, primary, secondary))
        })
        .min_by(|a, b| {
            (a.1 + 2 * a.2)
                .cmp(&(b.1 + 2 * b.2))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.1.cmp(&b.1))
        })
        .map(|(i, _, _)| children[i].id.clone())
}

pub(super) fn project(
    canvas: &Canvas,
    group_id: &str,
    area: Rect,
    selected_id: &str,
    previous: Viewport,
) -> Projection {
    let children = canvas.children(group_id);
    if children.is_empty() || area.width < 12 || area.height < 4 {
        return Projection {
            visible: Vec::new(),
            all: Vec::new(),
            viewport: previous,
            virtual_area: Rect::new(0, 0, 0, 0),
            offset_x: 0,
            offset_y: 0,
        };
    }
    let (cells, col_count, row_count) = compact_grid(&children);

    // A narrow terminal sees a window over the columns, not microscopic
    // cards. Keep its origin until the selection leaves the visible window.
    let visible_cols = col_count.min((area.width / 24).max(1) as usize);
    let selected_col = children
        .iter()
        .position(|n| n.id == selected_id)
        .map(|i| cells[i].0);
    let mut first_col = previous
        .first_col
        .min(col_count.saturating_sub(visible_cols));
    if let Some(selected_col) = selected_col {
        if selected_col < first_col {
            first_col = selected_col;
        }
        if selected_col >= first_col + visible_cols {
            first_col = selected_col + 1 - visible_cols;
        }
    }
    let slot_width = (area.width / visible_cols as u16).max(1);
    let box_width = slot_width.saturating_sub(1).min(32);
    // Four rows for a filled card, then enough clearance for a stem at
    // both ends of an orthogonal connector and its two visible corners.
    let row_pitch = 8usize;
    let visible_rows = ((area.height as usize - 4) / row_pitch) + 1;
    let selected_row = children
        .iter()
        .position(|n| n.id == selected_id)
        .map(|i| cells[i].1);
    let mut first_row = previous
        .first_row
        .min(row_count.saturating_sub(visible_rows));
    if let Some(selected_row) = selected_row {
        if selected_row < first_row {
            first_row = selected_row;
        }
        if selected_row >= first_row + visible_rows {
            first_row = selected_row + 1 - visible_rows;
        }
    }

    let viewport = Viewport {
        first_col,
        first_row,
    };
    let offset_x = first_col * slot_width as usize;
    let offset_y = first_row * row_pitch;
    let virtual_width = col_count * slot_width as usize;
    let virtual_height = row_count * row_pitch + 4;
    // Keep routing bounded for unusually large canvases. The ordinary case
    // uses the entire compact graph; a huge graph falls back to the window.
    let full_map = virtual_width <= u16::MAX as usize
        && virtual_height <= u16::MAX as usize
        && virtual_width.saturating_mul(virtual_height) <= 1_000_000;
    let mut visible = Vec::new();
    let mut all = Vec::new();
    for (node, (col, row)) in children.iter().zip(cells) {
        if full_map {
            let virtual_rect = Rect::new(
                (col * slot_width as usize) as u16,
                (row * row_pitch) as u16,
                box_width,
                4,
            );
            all.push(MapNode {
                id: node.id.clone(),
                title: node.title.clone(),
                rect: virtual_rect,
            });
        }
        if col >= first_col
            && col < first_col + visible_cols
            && row >= first_row
            && row < first_row + visible_rows
        {
            let cell_x = area.x + (col - first_col) as u16 * slot_width;
            let rect = Rect::new(
                cell_x,
                area.y + ((row - first_row) * row_pitch) as u16,
                box_width,
                4,
            );
            let mapped = MapNode {
                id: node.id.clone(),
                title: node.title.clone(),
                rect,
            };
            if !full_map {
                all.push(MapNode {
                    id: node.id.clone(),
                    title: node.title.clone(),
                    rect: Rect::new(rect.x - area.x, rect.y - area.y, rect.width, rect.height),
                });
            }
            visible.push(mapped);
        }
    }
    Projection {
        visible,
        all,
        viewport,
        virtual_area: if full_map {
            Rect::new(0, 0, virtual_width as u16, virtual_height as u16)
        } else {
            Rect::new(0, 0, area.width, area.height)
        },
        offset_x: if full_map { offset_x } else { 0 },
        offset_y: if full_map { offset_y } else { 0 },
    }
}

// -- nested frames (expanded groups) ----------------------------------------
//
// The ordinary map shows one parent's direct children. Groups that are
// expanded in the tree are instead drawn as frames with their own children
// inside (plus whatever leads to the selected node), so
// nodes under different groups sit on one map and an arrow between them can
// be routed across the frames.

/// Space between neighbouring cards of one level: wide enough for a vertical
/// arrow channel and a stem at each end, tall enough for a bend between rows.
const GAP_X: usize = 8;
const GAP_Y: usize = 4;
/// A frame's border plus one cell of clearance on every side.
const FRAME_PAD: usize = 2;
/// Free cells around the whole map, so an arrow can leave an outer card.
const MAP_MARGIN: usize = 2;
const CARD_HEIGHT: usize = 4;

pub(super) struct FrameBox {
    pub id: String,
    pub title: String,
    pub rect: Rect,
}

pub(super) struct NestedLayout {
    /// Selectable boxes: leaves and groups left collapsed at this depth.
    pub cards: Vec<MapNode>,
    /// Expanded groups, outermost first.
    pub frames: Vec<FrameBox>,
    pub width: usize,
    pub height: usize,
    /// Every shown box (card or frame) by node id.
    pub rects: HashMap<String, Rect>,
    /// Every node under the root → the shown box that stands for it (itself,
    /// or the nearest shown ancestor; the root itself for anything above).
    pub rep: HashMap<String, String>,
}

/// Whether `id` has children that can be laid out on a map: at least one,
/// every one with an authored position.
pub(super) fn positioned_children(canvas: &Canvas, id: &str) -> bool {
    let children = canvas.children(id);
    !children.is_empty() && children.iter().all(|n| n.x.is_some() && n.y.is_some())
}

/// The outermost ancestor of `base` (or `base` itself) whose children are all
/// positioned: the node whose map holds `base`'s map as a frame.
pub(super) fn map_root(canvas: &Canvas, base: &str) -> String {
    let mut current = base.to_string();
    while let Some(parent) = canvas.node(&current).and_then(|n| n.parent.clone()) {
        if positioned_children(canvas, &parent) {
            current = parent;
        } else {
            break;
        }
    }
    current
}

/// Every group under `root`, at any depth, whose children can be laid out as a
/// frame: what opening all the groups would open.
pub(super) fn openable_groups(canvas: &Canvas, root: &str) -> Vec<String> {
    let mut ids = Vec::new();
    subtree_ids(canvas, root, &mut ids);
    ids.retain(|id| positioned_children(canvas, id));
    ids
}

/// The map of the outermost group around `base`, with every group that is
/// expanded in the tree opened into a frame, or `None` when none is (the
/// plain one-level map then shows `base` itself).
pub(super) fn nested_for(app: &App, base: &str) -> Option<(String, NestedLayout)> {
    let root = map_root(&app.display_canvas, base);
    let selected = &app.rows.get(app.selected)?.node_id;
    let layout = nested_layout(&app.display_canvas, &root, &app.expanded, selected);
    (!layout.frames.is_empty()).then_some((root, layout))
}

struct Item {
    id: String,
    title: String,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    inner: Option<Vec<Item>>,
}

fn layout_level(
    canvas: &Canvas,
    parent: &str,
    expanded: &HashSet<String>,
    on_path: &HashSet<String>,
) -> (Vec<Item>, usize, usize) {
    let children = canvas.children(parent);
    if children.is_empty() {
        return (Vec::new(), 0, 0);
    }
    let (cells, cols, rows) = compact_grid(&children);
    let mut items: Vec<Item> = children
        .iter()
        .map(|n| {
            let title_width = n.title.chars().count();
            let open = positioned_children(canvas, &n.id)
                && (expanded.contains(&n.id) || on_path.contains(&n.id));
            if open {
                let (inner, inner_w, inner_h) = layout_level(canvas, &n.id, expanded, on_path);
                Item {
                    id: n.id.clone(),
                    title: n.title.clone(),
                    width: (inner_w + 2 * FRAME_PAD).max(title_width + 6),
                    height: inner_h + 2 * FRAME_PAD,
                    x: 0,
                    y: 0,
                    inner: Some(inner),
                }
            } else {
                Item {
                    id: n.id.clone(),
                    title: n.title.clone(),
                    width: (title_width + 4).clamp(14, 30),
                    height: CARD_HEIGHT,
                    x: 0,
                    y: 0,
                    inner: None,
                }
            }
        })
        .collect();
    let mut col_width = vec![0usize; cols];
    let mut row_height = vec![0usize; rows];
    for (item, &(c, r)) in items.iter().zip(&cells) {
        col_width[c] = col_width[c].max(item.width);
        row_height[r] = row_height[r].max(item.height);
    }
    let col_x: Vec<usize> = col_width
        .iter()
        .scan(0, |at, w| {
            let x = *at;
            *at += w + GAP_X;
            Some(x)
        })
        .collect();
    let row_y: Vec<usize> = row_height
        .iter()
        .scan(0, |at, h| {
            let y = *at;
            *at += h + GAP_Y;
            Some(y)
        })
        .collect();
    for (item, &(c, r)) in items.iter_mut().zip(&cells) {
        item.x = col_x[c];
        item.y = row_y[r];
    }
    let width = col_width.iter().sum::<usize>() + GAP_X * (cols - 1);
    let height = row_height.iter().sum::<usize>() + GAP_Y * (rows - 1);
    (items, width, height)
}

fn place(items: &[Item], ox: usize, oy: usize, out: &mut NestedLayout) {
    for item in items {
        let rect = Rect::new(
            (ox + item.x) as u16,
            (oy + item.y) as u16,
            item.width as u16,
            item.height as u16,
        );
        out.rects.insert(item.id.clone(), rect);
        match &item.inner {
            Some(inner) => {
                out.frames.push(FrameBox {
                    id: item.id.clone(),
                    title: item.title.clone(),
                    rect,
                });
                place(inner, ox + item.x + FRAME_PAD, oy + item.y + FRAME_PAD, out);
            }
            None => out.cards.push(MapNode {
                id: item.id.clone(),
                title: item.title.clone(),
                rect,
            }),
        }
    }
}

pub(super) fn subtree_ids(canvas: &Canvas, root: &str, out: &mut Vec<String>) {
    for child in canvas.children(root) {
        out.push(child.id.clone());
        subtree_ids(canvas, &child.id, out);
    }
}

/// The child of `group` that is `id` or holds it: the card an arrow from or
/// to `id` is drawn at when `id` itself is hidden inside a group that is not
/// open. `None` when `id` is not under `group`.
pub(super) fn child_rep(canvas: &Canvas, group: &str, id: &str) -> Option<String> {
    let mut at = id.to_string();
    loop {
        let parent = canvas.node(&at)?.parent.clone()?;
        if parent == group {
            return Some(at);
        }
        at = parent;
    }
}

/// `root`'s map with every group in `expanded` opened into a frame, and every
/// group on the way to `selected` opened too so the selection is always on
/// screen.
pub(super) fn nested_layout(
    canvas: &Canvas,
    root: &str,
    expanded: &HashSet<String>,
    selected: &str,
) -> NestedLayout {
    let mut on_path = HashSet::new();
    let mut at = canvas.node(selected).and_then(|n| n.parent.clone());
    while let Some(id) = at {
        if id == root {
            break;
        }
        at = canvas.node(&id).and_then(|n| n.parent.clone());
        on_path.insert(id);
    }
    let (items, width, height) = layout_level(canvas, root, expanded, &on_path);
    let mut out = NestedLayout {
        cards: Vec::new(),
        frames: Vec::new(),
        width: if items.is_empty() {
            0
        } else {
            width + 2 * MAP_MARGIN
        },
        height: if items.is_empty() {
            0
        } else {
            height + 2 * MAP_MARGIN
        },
        rects: HashMap::new(),
        rep: HashMap::new(),
    };
    place(&items, MAP_MARGIN, MAP_MARGIN, &mut out);
    let mut ids = Vec::new();
    subtree_ids(canvas, root, &mut ids);
    for id in ids {
        let mut at = id.clone();
        let rep = loop {
            if out.rects.contains_key(&at) {
                break at;
            }
            match canvas.node(&at).and_then(|n| n.parent.clone()) {
                Some(parent) if parent != root => at = parent,
                _ => break root.to_string(),
            }
        };
        out.rep.insert(id, rep);
    }
    out
}

/// The card to move to from `current` (a card, a frame or the root) by
/// screen geometry: sideways stays on the same visible row, up/down prefers
/// the same column.
pub(super) fn nested_neighbor(
    layout: &NestedLayout,
    current: &str,
    direction: Direction,
) -> Option<String> {
    let Some(from) = layout.rects.get(current).copied() else {
        // Not on this map (the root itself): enter at the first or last card.
        let reverse = matches!(direction, Direction::Up | Direction::Left);
        let order = |c: &&MapNode| (c.rect.y, c.rect.x);
        return if reverse {
            layout.cards.iter().max_by_key(order)
        } else {
            layout.cards.iter().min_by_key(order)
        }
        .map(|c| c.id.clone());
    };
    let (fx, fy) = (from.x as i32, from.y as i32);
    let (fr, fb) = (fx + from.width as i32, fy + from.height as i32);
    let fcx = fx + from.width as i32 / 2;
    layout
        .cards
        .iter()
        .filter(|c| c.id != current)
        .filter_map(|c| {
            let (cx, cy) = (c.rect.x as i32, c.rect.y as i32);
            let (cr, cb) = (cx + c.rect.width as i32, cy + c.rect.height as i32);
            let ccx = cx + c.rect.width as i32 / 2;
            let same_row = cy < fb && fy < cb;
            let score = match direction {
                Direction::Right if same_row && cx >= fr => cx - fr,
                Direction::Left if same_row && cr <= fx => fx - cr,
                Direction::Down if cy >= fb => (cy - fb) + 2 * (ccx - fcx).abs(),
                Direction::Up if cb <= fy => (fy - cb) + 2 * (ccx - fcx).abs(),
                _ => return None,
            };
            Some((c.id.clone(), score))
        })
        .min_by_key(|&(_, score)| score)
        .map(|(id, _)| id)
}

/// Scrolls the map as little as needed to keep `selected`'s card in view.
pub(super) fn nested_viewport(
    layout: &NestedLayout,
    selected: &str,
    view_width: u16,
    view_height: u16,
    previous: (usize, usize),
) -> (usize, usize) {
    let fit = |origin: usize, start: usize, end: usize, view: usize, total: usize| {
        let mut origin = origin;
        if start < origin + MAP_MARGIN {
            origin = start.saturating_sub(MAP_MARGIN);
        }
        if end + MAP_MARGIN > origin + view {
            origin = (end + MAP_MARGIN).saturating_sub(view);
        }
        origin.min(total.saturating_sub(view))
    };
    let (mut x, mut y) = previous;
    let (view_w, view_h) = (view_width as usize, view_height as usize);
    x = x.min(layout.width.saturating_sub(view_w));
    y = y.min(layout.height.saturating_sub(view_h));
    let rect = layout
        .rep
        .get(selected)
        .and_then(|id| layout.rects.get(id))
        .or_else(|| layout.rects.get(selected));
    if let Some(r) = rect {
        x = fit(
            x,
            r.x as usize,
            (r.x + r.width) as usize,
            view_w,
            layout.width,
        );
        y = fit(
            y,
            r.y as usize,
            (r.y + r.height) as usize,
            view_h,
            layout.height,
        );
    }
    (x, y)
}

#[cfg(test)]
pub(super) fn layout(
    canvas: &Canvas,
    group_id: &str,
    area: Rect,
    selected_id: &str,
) -> Vec<MapNode> {
    project(canvas, group_id, area, selected_id, Viewport::default()).visible
}

pub(super) fn hit_test(app: &App, area: Rect, col: u16, row: u16) -> Option<String> {
    let group_id = active_spatial_parent(app)?;
    let selected_id = &app.rows.get(app.selected)?.node_id;
    if let Some((root, layout)) = nested_for(app, &group_id) {
        let (ox, oy) = app
            .spatial_viewports
            .get(&format!("{root}#nested"))
            .map(|v| (v.first_col, v.first_row))
            .unwrap_or_default();
        let (x, y) = (
            col as i32 - area.x as i32 + ox as i32,
            row as i32 - area.y as i32 + oy as i32,
        );
        return layout
            .cards
            .iter()
            .find(|c| {
                x >= c.rect.x as i32
                    && x < (c.rect.x + c.rect.width) as i32
                    && y >= c.rect.y as i32
                    && y < (c.rect.y + c.rect.height) as i32
            })
            .map(|c| c.id.clone());
    }
    let previous = app
        .spatial_viewports
        .get(&group_id)
        .copied()
        .unwrap_or_default();
    project(&app.display_canvas, &group_id, area, selected_id, previous)
        .visible
        .into_iter()
        .find(|n| {
            col >= n.rect.x
                && col < n.rect.x + n.rect.width
                && row >= n.rect.y
                && row < n.rect.y + n.rect.height
        })
        .map(|n| n.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board of two groups, each holding a card and a nested group, with
    /// one arrow across the groups at the top and one across two levels.
    const NESTED: &str = concat!(
        "<!-- meshfox:canvas -->\n# Map\n<!-- meshfox:node id=\"root\" type=\"group\" -->\n",
        "## Backend\n<!-- meshfox:node id=\"backend\" type=\"group\" x=0 y=0 -->\n",
        "### API\n<!-- meshfox:node id=\"api\" x=0 y=0 w=240 h=90 -->\n",
        "### Database\n<!-- meshfox:node id=\"db\" type=\"group\" x=0 y=170 -->\n",
        "#### Schema\n<!-- meshfox:node id=\"schema\" x=0 y=0 w=240 h=90 -->\n",
        "#### Migrations\n<!-- meshfox:node id=\"migrations\" x=280 y=0 w=240 h=90 -->\n",
        "## Frontend\n<!-- meshfox:node id=\"frontend\" type=\"group\" x=760 y=0 -->\n",
        "### UI\n<!-- meshfox:node id=\"ui\" x=0 y=0 w=240 h=90 -->\n",
        "<!-- meshfox:edge from=\"api\" label=\"HTTP\" -->\n",
        "### Widgets\n<!-- meshfox:node id=\"widgets\" type=\"group\" x=0 y=170 -->\n",
        "#### Form\n<!-- meshfox:node id=\"form\" x=0 y=0 w=240 h=90 -->\n",
        "<!-- meshfox:edge from=\"schema\" label=\"validates\" -->\n",
        "#### Button\n<!-- meshfox:node id=\"button\" x=280 y=0 w=200 h=90 -->\n",
    );

    fn inside(outer: Rect, inner: Rect) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.x + inner.width <= outer.x + outer.width
            && inner.y + inner.height <= outer.y + outer.height
    }

    fn open(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn expanded_groups_open_into_frames_holding_their_members() {
        let canvas = Canvas::from_markdown(NESTED).unwrap();
        let mut groups = openable_groups(&canvas, "root");
        groups.sort();
        assert_eq!(groups, ["backend", "db", "frontend", "widgets"]);

        let one = nested_layout(&canvas, "root", &open(&["backend", "frontend"]), "root");
        let frames: Vec<&str> = one.frames.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(frames, ["backend", "frontend"]);
        let cards: HashSet<&str> = one.cards.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(cards, HashSet::from(["api", "db", "ui", "widgets"]));
        // A node inside a group left closed is drawn as that group's card.
        assert_eq!(one.rep["schema"], "db");
        assert_eq!(one.rep["api"], "api");
        assert_eq!(one.rep["backend"], "backend");

        let all = open(&["backend", "frontend", "db", "widgets"]);
        let two = nested_layout(&canvas, "root", &all, "root");
        for (member, group) in [("schema", "db"), ("db", "backend"), ("form", "widgets")] {
            assert!(
                inside(two.rects[group], two.rects[member]),
                "{member} must sit inside {group}"
            );
        }
        assert_eq!(two.rep["schema"], "schema");
        assert_eq!(two.cards.len(), 6);

        // Nothing expanded: no frame, so the plain map is drawn instead.
        assert!(nested_layout(&canvas, "root", &open(&[]), "root")
            .frames
            .is_empty());
    }

    #[test]
    fn the_path_to_the_selection_is_opened_even_when_not_expanded() {
        let canvas = Canvas::from_markdown(NESTED).unwrap();
        let layout = nested_layout(
            &canvas,
            "root",
            &open(&["backend", "frontend"]),
            "migrations",
        );
        assert!(layout.frames.iter().any(|f| f.id == "db"));
        assert!(layout.rects.contains_key("migrations"));
        assert!(!layout.frames.iter().any(|f| f.id == "widgets"));
    }

    #[test]
    fn the_map_root_is_the_outermost_group_with_positioned_children() {
        let canvas = Canvas::from_markdown(NESTED).unwrap();
        assert_eq!(map_root(&canvas, "db"), "root");
        assert_eq!(map_root(&canvas, "backend"), "root");
        assert_eq!(map_root(&canvas, "root"), "root");
    }

    #[test]
    fn nested_neighbors_follow_the_screen_across_frames() {
        let canvas = Canvas::from_markdown(NESTED).unwrap();
        let layout = nested_layout(
            &canvas,
            "root",
            &open(&["backend", "frontend", "db", "widgets"]),
            "root",
        );
        let go = |from: &str, d| nested_neighbor(&layout, from, d);
        assert_eq!(go("api", Direction::Right).as_deref(), Some("ui"));
        assert_eq!(go("ui", Direction::Left).as_deref(), Some("api"));
        assert_eq!(go("api", Direction::Down).as_deref(), Some("schema"));
        assert_eq!(
            go("schema", Direction::Right).as_deref(),
            Some("migrations")
        );
        assert_eq!(go("migrations", Direction::Right).as_deref(), Some("form"));
        assert_eq!(go("api", Direction::Up), None);
        // Entering from the root (not itself on the map) picks the first card.
        assert_eq!(go("root", Direction::Down).as_deref(), Some("api"));
    }

    #[test]
    fn a_map_that_fits_does_not_scroll_and_one_that_does_follows_the_selection() {
        let canvas = Canvas::from_markdown(NESTED).unwrap();
        let layout = nested_layout(
            &canvas,
            "root",
            &open(&["backend", "frontend", "db", "widgets"]),
            "root",
        );
        assert_eq!(nested_viewport(&layout, "api", 400, 100, (0, 0)), (0, 0));
        let (x, _) = nested_viewport(&layout, "button", 40, 20, (0, 0));
        let button = layout.rects["button"];
        assert!(
            x + 40 >= (button.x + button.width) as usize,
            "button in view: x={x}"
        );
    }

    #[test]
    fn positioned_rows_compact_body_sized_gaps() {
        let canvas = Canvas::from_markdown(concat!(
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "## Group\n<!-- meshfox:node id=\"group\" type=\"group\" -->\n",
            "### A\n<!-- meshfox:node id=\"a\" x=0 y=0 w=240 h=112 -->\n",
            "### B\n<!-- meshfox:node id=\"b\" x=280 y=0 w=240 h=112 -->\n",
            "### C\n<!-- meshfox:node id=\"c\" x=0 y=800 w=240 h=112 -->\n",
        ))
        .unwrap();
        let nodes = layout(&canvas, "group", Rect::new(0, 0, 60, 15), "a");
        let a = nodes.iter().find(|n| n.id == "a").unwrap();
        let b = nodes.iter().find(|n| n.id == "b").unwrap();
        let c = nodes.iter().find(|n| n.id == "c").unwrap();
        assert_eq!(a.rect.y, b.rect.y);
        assert_eq!(c.rect.y - a.rect.y, 8);
        assert!(b.rect.x > a.rect.x);
    }

    #[test]
    fn narrow_view_tracks_selected_column() {
        let canvas = Canvas::from_markdown(concat!(
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "## Group\n<!-- meshfox:node id=\"group\" type=\"group\" -->\n",
            "### A\n<!-- meshfox:node id=\"a\" x=0 y=0 w=240 h=112 -->\n",
            "### B\n<!-- meshfox:node id=\"b\" x=280 y=0 w=240 h=112 -->\n",
            "### C\n<!-- meshfox:node id=\"c\" x=560 y=0 w=240 h=112 -->\n",
            "### D\n<!-- meshfox:node id=\"d\" x=840 y=0 w=240 h=112 -->\n",
        ))
        .unwrap();
        let nodes = layout(&canvas, "group", Rect::new(0, 0, 50, 10), "d");
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().any(|n| n.id == "d"));
        assert!(nodes.iter().all(|n| n.rect.width >= 18));
    }

    #[test]
    fn viewport_stays_put_until_selection_reaches_an_edge() {
        let canvas = Canvas::from_markdown(concat!(
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "## Group\n<!-- meshfox:node id=\"group\" -->\n",
            "### A\n<!-- meshfox:node id=\"a\" x=0 y=0 w=240 h=100 -->\n",
            "### B\n<!-- meshfox:node id=\"b\" x=0 y=160 w=240 h=100 -->\n",
            "### C\n<!-- meshfox:node id=\"c\" x=0 y=320 w=240 h=100 -->\n",
            "### D\n<!-- meshfox:node id=\"d\" x=0 y=480 w=240 h=100 -->\n",
        ))
        .unwrap();
        let area = Rect::new(0, 0, 40, 19); // two visible rows
        let a = project(&canvas, "group", area, "a", Viewport::default());
        let b = project(&canvas, "group", area, "b", a.viewport);
        assert_eq!(a.viewport.first_row, b.viewport.first_row);
        let c = project(&canvas, "group", area, "c", b.viewport);
        assert_eq!(c.viewport.first_row, 1);
        let back_to_b = project(&canvas, "group", area, "b", c.viewport);
        assert_eq!(back_to_b.viewport.first_row, 1);
    }

    #[test]
    fn readme_neighboring_lower_nodes_keep_the_same_window() {
        let canvas =
            Canvas::from_markdown(include_str!("../../../../ARCHITECTURE.canvas.md")).unwrap();
        let area = Rect::new(0, 0, 128, 35);
        let first = project(
            &canvas,
            "component-diagram",
            area,
            "worker-lock",
            Viewport::default(),
        );
        let second = project(
            &canvas,
            "component-diagram",
            area,
            "web-dist-bundle",
            first.viewport,
        );
        assert_eq!(first.viewport.first_col, second.viewport.first_col);
        assert_eq!(first.viewport.first_row, second.viewport.first_row);
        assert_eq!(
            first
                .all
                .iter()
                .map(|n| (&n.id, n.rect))
                .collect::<Vec<_>>(),
            second
                .all
                .iter()
                .map(|n| (&n.id, n.rect))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn readme_horizontal_navigation_follows_visible_rows_and_columns() {
        let canvas =
            Canvas::from_markdown(include_str!("../../../../ARCHITECTURE.canvas.md")).unwrap();
        let next = |id, direction| neighbor(&canvas, "component-diagram", id, direction);
        assert_eq!(
            next("coordinator-resolve", Direction::Right).as_deref(),
            Some("worker-lock")
        );
        assert_eq!(
            next("worker-lock", Direction::Left).as_deref(),
            Some("coordinator-resolve")
        );
        assert_eq!(
            next("worker-axum-http-server", Direction::Right).as_deref(),
            Some("web-dist-bundle")
        );
        assert_eq!(
            next("web-dist-bundle", Direction::Left).as_deref(),
            Some("worker-axum-http-server")
        );
        // Authored x differs by 60px, but these cards occupy one compact
        // column on different rows. Neither is a horizontal neighbor.
        assert_eq!(next("worker-lock", Direction::Right), None);
        assert_eq!(next("web-dist-bundle", Direction::Right), None);
    }
}
