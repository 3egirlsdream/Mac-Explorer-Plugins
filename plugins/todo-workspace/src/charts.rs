//! Pure geometric SVG builders rendered on transparent Skia `canvas` surfaces.
//! All SVGs deliberately contain zero text nodes so labels are overlaid by native A2UI `text`
//! widgets that automatically follow Light/Dark `TextPrimaryBrush` and `TextMutedBrush`.

use std::f64::consts::PI;

/// Circular progress / countdown ring SVG (neutral translucent track + rounded arc).
pub fn progress_ring_svg(size: u32, ratio: f64, stroke_width: f64, accent_hex: &str) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let s = size as f64;
    let c = s / 2.0;
    let r = (c - stroke_width / 2.0 - 1.0).max(2.0);
    let circumference = 2.0 * PI * r;
    let dash = circumference * clamped;
    let gap = (circumference - dash).max(0.0);

    let arc = if clamped <= 0.001 {
        String::new()
    } else if clamped >= 0.999 {
        format!(
            r##"<circle cx="{c:.2}" cy="{c:.2}" r="{r:.2}" fill="none" stroke="{accent_hex}" stroke-width="{stroke_width:.2}"/>"##
        )
    } else {
        // Start from 12 o'clock using rotate(-90)
        format!(
            r##"<circle cx="{c:.2}" cy="{c:.2}" r="{r:.2}" fill="none" stroke="{accent_hex}" stroke-width="{stroke_width:.2}" stroke-linecap="round" stroke-dasharray="{dash:.2} {gap:.2}" transform="rotate(-90 {c:.2} {c:.2})"/>"##
        )
    };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}"><circle cx="{c:.2}" cy="{c:.2}" r="{r:.2}" fill="none" stroke="#8E8E93" stroke-opacity="0.22" stroke-width="{stroke_width:.2}"/>{arc}</svg>"##
    )
}

/// 7-day rounded vertical bar chart with translucent daily-goal reference line.
pub fn weekly_bars_svg(counts: &[usize; 7], goal: u32, width: u32, height: u32) -> String {
    let max_count = counts.iter().copied().max().unwrap_or(0).max(goal as usize).max(1) as f64;
    let pad_x = 12.0;
    let pad_top = 12.0;
    let pad_bot = 8.0;
    let plot_w = (width as f64) - pad_x * 2.0;
    let plot_h = (height as f64) - pad_top - pad_bot;
    let slot = plot_w / 7.0;
    let bar_w = (slot * 0.48).clamp(10.0, 32.0);
    let goal_y = pad_top + plot_h * (1.0 - (goal as f64 / max_count).clamp(0.0, 1.0));

    let mut body = format!(
        r##"<line x1="{pad_x:.1}" y1="{goal_y:.1}" x2="{:.1}" y2="{goal_y:.1}" stroke="#8E8E93" stroke-opacity="0.35" stroke-width="1" stroke-dasharray="4 4"/>"##,
        width as f64 - pad_x
    );

    for (i, &cnt) in counts.iter().enumerate() {
        let cx = pad_x + slot * (i as f64 + 0.5);
        let x = cx - bar_w / 2.0;
        let track_y = pad_top;
        body.push_str(&format!(
            r##"<rect x="{x:.1}" y="{track_y:.1}" width="{bar_w:.1}" height="{plot_h:.1}" rx="6" fill="#8E8E93" fill-opacity="0.10"/>"##
        ));
        if cnt > 0 {
            let h = ((cnt as f64 / max_count) * plot_h).max(6.0).min(plot_h);
            let y = pad_top + plot_h - h;
            let color = if i == 6 {
                "#007AFF"
            } else if cnt >= goal as usize {
                "#34C759"
            } else {
                "#5AC8FA"
            };
            body.push_str(&format!(
                r##"<rect x="{x:.1}" y="{y:.1}" width="{bar_w:.1}" height="{h:.1}" rx="6" fill="{color}"/>"##
            ));
        }
    }

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">{body}</svg>"##
    )
}

/// 10-week (70-day) activity heatmap ordered column-by-column (oldest week left, current week right).
pub fn heatmap_svg(counts_70: &[usize], width: u32, height: u32) -> String {
    let cols = 10usize;
    let rows = 7usize;
    let gap = 5.0;
    let pad = 4.0;
    let avail_w = (width as f64) - pad * 2.0 - gap * (cols as f64 - 1.0);
    let avail_h = (height as f64) - pad * 2.0 - gap * (rows as f64 - 1.0);
    let cell = (avail_w / cols as f64).min(avail_h / rows as f64).max(6.0);
    let grid_w = cell * cols as f64 + gap * (cols as f64 - 1.0);
    let grid_h = cell * rows as f64 + gap * (rows as f64 - 1.0);
    let ox = ((width as f64) - grid_w) / 2.0;
    let oy = ((height as f64) - grid_h) / 2.0;
    let rx = (cell * 0.24).clamp(2.0, 4.5);

    let mut rects = String::new();
    for idx in 0..(cols * rows) {
        let col = idx / rows;
        let row = idx % rows;
        let cnt = counts_70.get(idx).copied().unwrap_or(0);
        let (fill, opacity) = match cnt {
            0 => ("#8E8E93", 0.14),
            1 => ("#34C759", 0.35),
            2 => ("#34C759", 0.56),
            3..=4 => ("#34C759", 0.78),
            _ => ("#34C759", 1.0),
        };
        let x = ox + col as f64 * (cell + gap);
        let y = oy + row as f64 * (cell + gap);
        rects.push_str(&format!(
            r##"<rect x="{x:.1}" y="{y:.1}" width="{cell:.1}" height="{cell:.1}" rx="{rx:.1}" fill="{fill}" fill-opacity="{opacity:.2}"/>"##
        ));
    }

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">{rects}</svg>"##
    )
}
