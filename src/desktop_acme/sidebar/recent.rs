//! Recent sessions section: grouped rows with a refresh header.

use super::super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UiAction};
use super::super::chrome::{
    HEADER_H, HEADER_SIZE, RECENT_H, REFRESH_H, REFRESH_W, ROW_GAP, fits, visible,
};
use super::super::model::{ChromeModel, NodeKey, RecentGroup, RecentModel};
use super::super::paint::{self, TextSpec};
use super::super::tree;
use super::{CHEVRON_PAD, CHEVRON_W, Column, GROUP_H, INDENT, chevron};

/// Recent sessions: a header with the refresh button, then grouped rows inside a clip.
pub(super) fn recent_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> ([f32; 4], f32) {
    let title = canvas.t("RECENT", "最近工作階段");
    let color = canvas.theme.colors.muted_foreground;
    let label_rect = [col.x, y, (col.w - REFRESH_W).max(0.0), REFRESH_H];
    let slot = [col.x + CHEVRON_PAD, y, CHEVRON_W, REFRESH_H];
    chevron(canvas, slot, !model.recent_collapsed, color);
    canvas.label(
        [
            label_rect[0] + 24.0,
            label_rect[1],
            (label_rect[2] - 24.0).max(0.0),
            label_rect[3],
        ],
        title,
        TextSpec::ui(HEADER_SIZE).bold(),
        color,
    );
    if fits(label_rect, col.clip) {
        canvas.hit(label_rect, UiAction::ToggleRecent);
    }
    let refresh = [col.x + col.w - REFRESH_W, y, REFRESH_W, REFRESH_H];
    if fits(refresh, col.clip) {
        canvas.button(refresh, "↻", ButtonKind::Icon, UiAction::RefreshSessions);
    }
    if model.recent_collapsed {
        return ([col.x, y + REFRESH_H, col.w, 0.0], 0.0);
    }
    let list_y = y + REFRESH_H + ROW_GAP;
    let list = [col.x, list_y, col.w, (bottom - list_y).max(0.0)];
    paint::push_clip(canvas.scene, list);
    let start = list_y - model.recent_scroll.max(0.0);
    let mut ry = start;
    if model.recent_groups.is_empty() {
        let text = canvas.t("No recent sessions", "尚無最近工作階段");
        let hint = canvas.t(
            "Past sessions appear here to resume",
            "過去的工作階段會顯示在此以供恢復",
        );
        let color = canvas.theme.colors.muted_foreground;
        let r1 = [col.x, ry, col.w, HEADER_H];
        if visible(r1, list).is_some() {
            canvas.label(r1, text, TextSpec::ui(SMALL_SIZE), color);
        }
        ry += HEADER_H + 2.0;
        let r2 = [col.x, ry, col.w, HEADER_H];
        if visible(r2, list).is_some() {
            canvas.label(r2, hint, TextSpec::ui(TINY_SIZE), color);
        }
        ry += HEADER_H + ROW_GAP;
    } else {
        for group in &model.recent_groups {
            ry = recent_group(canvas, col, list, ry, group);
        }
    }
    paint::pop_clip(canvas.scene);
    (list, ry - start)
}

/// A group header, then its items when expanded.
fn recent_group(
    canvas: &mut Canvas<'_>,
    col: Column,
    clip: [f32; 4],
    y: f32,
    group: &RecentGroup,
) -> f32 {
    group_header(canvas, clip, [col.x, y, col.w, GROUP_H], group);
    let mut y = y + GROUP_H + ROW_GAP;
    if group.expanded {
        if group.items.is_empty() {
            let text = if matches!(group.key.as_str(), "agy" | "sigma") {
                canvas.t("History source not connected", "歷史來源尚未接入")
            } else {
                canvas.t("No sessions", "尚無工作階段")
            };
            let r = [col.x + INDENT, y, (col.w - INDENT).max(0.0), HEADER_H];
            if visible(r, clip).is_some() {
                canvas.label(
                    r,
                    text,
                    TextSpec::ui(TINY_SIZE),
                    canvas.theme.colors.muted_foreground,
                );
            }
            y += HEADER_H + ROW_GAP;
        }
        for item in &group.items {
            let r = [col.x + INDENT, y, (col.w - INDENT).max(0.0), RECENT_H];
            recent_row(canvas, clip, r, item);
            y += RECENT_H + ROW_GAP;
        }
    }
    y
}

fn group_header(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], group: &RecentGroup) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    if canvas.hovered(vis) {
        canvas.fill(vis, c.ghost_hover, canvas.theme.radii.md);
    }
    canvas.hit(
        vis,
        UiAction::ToggleNode(NodeKey::RecentGroup(group.key.clone())),
    );
    let slot = [r[0] + CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
    chevron(canvas, slot, group.expanded, c.muted_foreground);
    let count = if group.items.is_empty() && matches!(group.key.as_str(), "agy" | "sigma") {
        "—".into()
    } else {
        group.items.len().to_string()
    };
    let count_spec = TextSpec::ui(TINY_SIZE);
    let count_w = canvas.painter.measure(&count, count_spec).width;
    let count_x = r[0] + r[2] - 8.0 - count_w;
    canvas.label(
        [count_x, r[1], count_w, r[3]],
        &count,
        count_spec,
        c.muted_foreground,
    );
    let title_x = slot[0] + CHEVRON_W + CHEVRON_PAD;
    let title_w = (count_x - 6.0 - title_x).max(0.0);
    canvas.label(
        [title_x, r[1], title_w, r[3]],
        tree::group_label(&group.key, canvas.zh),
        TextSpec::ui(SMALL_SIZE).bold(),
        c.foreground,
    );
}

fn recent_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], item: &RecentModel) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    let hover = !item.pending && canvas.hovered(vis);
    let fill = if hover { c.ghost_hover } else { c.muted };
    canvas.panel(r, fill, c.border, canvas.theme.radii.md);
    let (title_color, detail_color) = if item.pending {
        (c.muted_foreground, c.muted_foreground)
    } else {
        (c.foreground, c.muted_foreground)
    };
    let inner_w = (r[2] - 20.0).max(0.0);
    canvas.label(
        [r[0] + 10.0, r[1] + 5.0, inner_w, 17.0],
        &item.title,
        TextSpec::ui(SMALL_SIZE),
        title_color,
    );
    canvas.label(
        [r[0] + 10.0, r[1] + 22.0, inner_w, 14.0],
        &item.detail,
        TextSpec::ui(TINY_SIZE),
        detail_color,
    );
    if !item.pending {
        let action = match item.tab_id {
            Some(tab_id) => UiAction::SwitchTab(tab_id),
            None => UiAction::Resume(item.id.clone()),
        };
        canvas.hit(vis, action);
    }
}
