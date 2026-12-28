use super::*;
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateFromHDC, GdipCreatePen1, GdipDeleteGraphics, GdipDeletePen, GdipDrawArc,
    GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput,
    SmoothingModeAntiAlias, UnitPixel,
};

pub(super) fn color(i: usize) -> u32 {
    const SWATCH: [u32; 12] = [
        0x78afff, 0x50d2b8, 0xf5bb70, 0xb69af8, 0xfb907d, 0x65c5eb, 0xd8dc77, 0xe599ca, 0x7dd798,
        0xb3bff5, 0xeeb491, 0x88c7c0,
    ];
    SWATCH[i % SWATCH.len()]
}

pub(super) fn branch(f: &Folder, i: usize) -> u32 {
    let parent = f.layer[i].0;
    let k = f.layer[..i].iter().filter(|v| v.0 == parent).count();
    let palette = if parent.is_multiple_of(2) {
        [
            0x5495ed, 0x8a84ef, 0x55c2e1, 0xb999fe, 0x86c9ff, 0x6995bc, 0x6471c5, 0x678fae,
        ]
    } else {
        [
            0x35b79c, 0x9ad483, 0x68b9ae, 0x97d7c6, 0xf3cb7a, 0x88b893, 0xe9ad7e, 0x63ccb3,
        ]
    };
    palette[k % 8]
}
#[derive(Default)]
pub(super) struct Ring {
    token: usize,
    center: (i32, i32),
    radius: f32,
    up: bool,
    arcs: Vec<(f32, Jump)>,
    outer: Vec<(f32, Jump)>,
    pub(super) progress: f32,
    pub(super) unroll: f32,
    pub(super) first: usize,
    pub(super) cap: usize,
    bars: Vec<(RECT, Jump)>,
}
impl Drop for Ring {
    fn drop(&mut self) {
        if self.token != 0 {
            unsafe { GdiplusShutdown(self.token) }
        }
    }
}
unsafe fn centered(dc: HDC, x: i32, y: i32, width: i32, t: &str, ink: u32, sz: i32) {
    let font = CreateFontW(
        -sz,
        0,
        0,
        0,
        600,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w!("Segoe UI Variable Text"),
    );
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, ui::rgb(ink));
    let mut area = rect(x - width / 2, y - sz / 2 - 5, width, sz + 10);
    DrawTextW(
        dc,
        wide(t).as_ptr(),
        -1,
        &mut area,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}
fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
// Both tracks share one center and one angular scale. Adjacent slices
// therefore stay in order even when reversing a transition mid-frame.
struct Bend {
    sweep: f32,
    radius: f32,
    cy: f32,
    thickness: f32,
}
impl Bend {
    fn new(t: f32, radius: f32, top: f32, y: f32) -> Self {
        let u = smooth(t / 0.59);
        let sweep = (1. - u).max(0.018);
        let half = std::f32::consts::PI * sweep;
        let r = radius / half.min(std::f32::consts::FRAC_PI_2).sin();
        let thickness = radius + (36. - radius) * u;
        let height = r * (1. - half.cos()) + thickness * 0.52 * half.cos().max(0.);
        let bottom = y + height / 2. + (top + height / 2. - y) * smooth((u - 0.32) / 0.68);
        Self {
            sweep,
            radius: r,
            cy: bottom - r,
            thickness,
        }
    }
}
impl Ring {
    pub(super) fn clear(&mut self) {
        self.bars.clear();
        self.arcs.clear();
        self.outer.clear();
    }
    pub(super) fn target(&self, p: POINT) -> Option<Jump> {
        if self.unroll > 0. {
            return self
                .bars
                .iter()
                .find(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
                .map(|(_, j)| *j);
        }
        if self.arcs.is_empty() {
            return None;
        }
        let dx = (p.x - self.center.0) as f32;
        let dy = (p.y - self.center.1) as f32;
        let distance = dx.hypot(dy);
        if distance < self.radius * if self.outer.is_empty() { 0.58 } else { 0.49 } {
            return self.up.then_some(Jump::Up);
        }
        if distance > self.radius + 5. {
            return None;
        }
        let angle = dx.atan2(-dy).to_degrees().rem_euclid(360.);
        let track = if !self.outer.is_empty() && distance >= self.radius * 0.79 {
            &self.outer
        } else {
            &self.arcs
        };
        track.iter().find(|(end, _)| angle < *end).map(|v| v.1)
    }
    pub(super) unsafe fn draw(
        &mut self,
        dc: HDC,
        area: RECT,
        f: &Folder,
        blocks: &[Node],
        hover: Option<Jump>,
        up: bool,
    ) {
        let [_, _, ink, muted, accent, _, _, _] = colors();
        let x = (area.left + area.right) / 2;
        let y = (area.top + area.bottom) / 2;
        let radius =
            (((area.right - area.left).min(area.bottom - area.top) / 2) - 14).max(1) as f32;
        let radius = radius * (0.86 + 0.14 * self.progress);
        self.center = (x, y);
        self.radius = radius;
        self.up = up;
        if self.token == 0 {
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                ..Default::default()
            };
            if GdiplusStartup(&mut self.token, &input, nil()) != 0 {
                text(
                    dc,
                    area,
                    "Chart unavailable. Switch to Treemap.",
                    muted,
                    15,
                    false,
                );
                return;
            }
        }
        let mut origin = POINT::default();
        SetViewportOrgEx(dc, 0, 0, &mut origin);
        let mut g = nil();
        if GdipCreateFromHDC(dc, &mut g) != 0 {
            SetViewportOrgEx(dc, origin.x, origin.y, nil());
            return;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        // Confine moving arcs to the visualization panel.
        use windows_sys::Win32::Graphics::GdiPlus::{CombineModeIntersect, GdipSetClipRectI};
        GdipSetClipRectI(
            g,
            area.left + origin.x,
            area.top + origin.y,
            area.right - area.left,
            area.bottom - area.top,
            CombineModeIntersect,
        );
        let sum = blocks.iter().map(|n| n.bytes as f64).sum::<f64>().max(1.);
        let layered = !f.layer.is_empty();
        let t = self.unroll;
        let mut ranks = Vec::new();
        if t > 0. {
            for (j, n) in f
                .children
                .iter()
                .enumerate()
                .skip(self.first)
                .take(self.cap)
            {
                if n.bytes > 0 {
                    ranks.push((Jump::Child(j), n, color(j)));
                }
            }
            let room = self.cap.saturating_sub(ranks.len()).min(8);
            for (k, (_, n)) in f.layer.iter().enumerate().take(room) {
                ranks.push((Jump::Nested(k), n, branch(f, k)));
            }
        }
        let gap = ((area.bottom - area.top - 18) / ranks.len().max(1) as i32).clamp(24, 72);
        let height = (gap - 29).clamp(6, 24);
        let max = ranks
            .iter()
            .map(|(_, n, _)| n.bytes)
            .max()
            .unwrap_or(1)
            .max(1);
        let span = area.right - area.left - 36;
        let bar = |index: usize| {
            let len = (span as f64 * ranks[index].1.bytes as f64 / max as f64).round() as i32;
            rect(
                area.left + 18,
                area.top + 8 + index as i32 * gap + 23,
                len.max(2),
                height,
            )
        };
        let bend = Bend::new(t, radius, (area.top + 5) as f32, y as f32);
        let draw_arc = |start: f32, sweep: f32, mid: f32, width: f32, tint: u32, lift: f32| {
            if t >= 0.70 {
                return;
            }
            if sweep <= 0.01 {
                return;
            }
            let gap = if sweep >= 359.99 {
                0.
            } else {
                (135. / radius).min(sweep * 0.21)
            };
            let mut pen = nil();
            let lift = if t == 0. { lift } else { 0. };
            let r = bend.radius - (1. - mid) * bend.thickness + lift * 0.5;
            let weight = bend.thickness * width + lift;
            let angle = 90. + (start - 180. + gap / 2.) * bend.sweep;
            let arc = (sweep - gap) * bend.sweep;
            let cx = x as f32;
            let cy = bend.cy;
            let tint = ui::mix(tint, colors()[1], smooth((t - 0.55) / 0.15));
            if GdipCreatePen1(0xff000000 | tint, weight, UnitPixel, &mut pen) == 0 {
                GdipDrawArc(
                    g,
                    pen,
                    cx + origin.x as f32 - r,
                    cy + origin.y as f32 - r,
                    r * 2.,
                    r * 2.,
                    angle,
                    arc,
                );
                GdipDeletePen(pen);
            }
        };
        let mut start = 0f32;
        let mut labels = Vec::new();
        let mut focus = None;
        for (i, n) in blocks.iter().enumerate() {
            let j = f.children.iter().position(|a| a.id == n.id);
            let action = j
                .map(Jump::Child)
                .unwrap_or(Jump::More(f.offset + 24 < f.count));
            let active = hover == Some(action);
            if active {
                focus = Some(n);
            }
            let fraction = n.bytes as f64 / sum;
            let end = if i + 1 == blocks.len() {
                360.
            } else {
                start + 360. * fraction as f32
            };
            self.arcs.push((end, action));
            let sweep = end - start;
            let mid = if layered { 0.63 } else { 0.79 };
            let r = radius * mid;
            let tint = j.map(color).unwrap_or(0x909aad);
            draw_arc(
                start,
                sweep,
                mid,
                if layered { 0.28 } else { 0.42 },
                tint,
                if active { 4. } else { 0. },
            );
            if layered {
                let mut cursor = start;
                for (k, (parent, child)) in f.layer.iter().enumerate() {
                    if Some(*parent) != j {
                        continue;
                    }
                    let next = (cursor + 360. * (child.bytes as f64 / sum) as f32).min(end);
                    if next <= cursor {
                        continue;
                    }
                    let cmd = Jump::Nested(k);
                    let lit = hover == Some(cmd);
                    if lit {
                        focus = Some(child);
                    }
                    draw_arc(
                        cursor,
                        next - cursor,
                        0.9,
                        0.2,
                        branch(f, k),
                        if lit {
                            8.
                        } else if active {
                            3.
                        } else {
                            0.
                        },
                    );
                    self.outer.push((next, cmd));
                    cursor = next;
                }
                if cursor < end {
                    draw_arc(
                        cursor,
                        end - cursor,
                        0.9,
                        0.2,
                        0x586677,
                        if active { 3. } else { 0. },
                    );
                    self.outer.push((end, action));
                }
            }
            if sweep > 23. && radius >= 135. {
                let angle = (start + sweep / 2.).to_radians();
                labels.push((
                    x + (angle.sin() * r) as i32,
                    y - (angle.cos() * r) as i32,
                    if !up && sweep > 42. {
                        format!("{}  {:.0}%", n.name.trim_end_matches('\\'), fraction * 100.)
                    } else {
                        format!("{:.0}%", fraction * 100.)
                    },
                ));
            }
            start = end;
        }
        GdipDeleteGraphics(g);
        SetViewportOrgEx(dc, origin.x, origin.y, nil());
        if t >= 0.12 {
            if t >= 0.59 {
                let card = colors()[1];
                for (i, &(action, n, tint)) in ranks.iter().enumerate() {
                    let delay = 0.11 * i as f32 / ranks.len().max(1) as f32;
                    let reveal = smooth((t - 0.59 - delay) / 0.30);
                    if reveal == 0. {
                        continue;
                    }
                    let mut r = bar(i);
                    // Slide the labels up as the last ribbon dissolves.
                    let slide = (25. * (1. - smooth((t - 0.59) / 0.17))) as i32;
                    r.top += slide;
                    r.bottom += slide;
                    r.right = r.left + ((r.right - r.left) as f32 * reveal).round().max(1.) as i32;
                    let ink = ui::mix(card, ink, reveal);
                    let muted = ui::mix(card, muted, reveal);
                    let tint = ui::mix(card, tint, reveal);
                    let row = rect(r.left - 6, r.top - 23, span + 12, gap);
                    let active = hover == Some(action);
                    if active {
                        fill(dc, row, colors()[5], 5);
                    }
                    let label = if let Jump::Nested(k) = action {
                        format!("{}  ›  {}", f.children[f.layer[k].0].name, n.name)
                    } else {
                        n.name.clone()
                    };
                    text(
                        dc,
                        rect(r.left, r.top - 23, span - 145, 22),
                        &label,
                        ink,
                        15,
                        true,
                    );
                    text(
                        dc,
                        rect(r.left + span - 140, r.top - 23, 145, 22),
                        &format!(
                            "{:.1}%   ·   {}",
                            100. * n.bytes as f64 / sum,
                            size(n.bytes)
                        ),
                        muted,
                        14,
                        false,
                    );
                    fill(
                        dc,
                        rect(r.left, r.top, span, height),
                        ui::mix(card, tint, 0.10),
                        0,
                    );
                    gradient(
                        dc,
                        r,
                        ui::mix(tint, card, 0.34),
                        if active {
                            ui::mix(tint, 0xffffff, 0.25)
                        } else {
                            tint
                        },
                        false,
                    );
                    self.bars.push((row, action));
                }
                if ranks.is_empty() {
                    text(dc, area, "No indexed bytes on this page", muted, 15, false);
                }
            }
            return;
        }
        let fade = smooth(t / 0.12);
        let card = colors()[1];
        let ink = ui::mix(ink, card, fade);
        let muted = ui::mix(muted, card, fade);
        let accent = ui::mix(accent, card, fade);
        if t == 0. {
            for (a, b, t) in labels {
                centered(dc, a, b, 82, &t, 0x112032, 14);
            }
        }
        let width = (radius * if layered { 0.86 } else { 1.02 }) as i32;
        let (name, value) = focus.map_or(
            (
                f.path
                    .trim_end_matches('\\')
                    .rsplit('\\')
                    .next()
                    .unwrap_or("Indexed"),
                f.total,
            ),
            |n| (n.name.as_str(), n.bytes),
        );
        centered(dc, x, y - 29, width, name, muted, 15);
        centered(
            dc,
            x,
            y,
            width,
            &size(value),
            ink,
            if radius > 170. { 25 } else { 20 },
        );
        let detail = if focus.is_some() {
            format!("{:.1}%", 100. * value as f64 / sum)
        } else if up {
            "↑  Up one level".into()
        } else {
            format!("{} drive{}", f.count, if f.count == 1 { "" } else { "s" })
        };
        centered(dc, x, y + 29, width, &detail, accent, 14);
    }
}

#[test]
fn angle_hits_match_clockwise_arcs() {
    let r = Ring {
        bars: Vec::new(),
        radius: 100.,
        up: true,
        outer: Vec::new(),
        arcs: vec![(90., Jump::Child(2)), (360., Jump::Child(4))],
        ..Default::default()
    };
    assert_eq!(r.target(POINT { x: 50, y: -50 }), Some(Jump::Child(2)));
    assert_eq!(r.target(POINT { x: -80, y: 0 }), Some(Jump::Child(4)));
    assert_eq!(r.target(POINT { x: 0, y: 0 }), Some(Jump::Up));
    assert_eq!(r.target(POINT { x: 85, y: 85 }), None);
}

#[test]
fn outer_ring_has_distinct_targets() {
    let r = Ring {
        bars: Vec::new(),
        radius: 100.,
        up: true,
        arcs: vec![(360., Jump::Child(1))],
        outer: vec![(180., Jump::Nested(3)), (360., Jump::Child(1))],
        ..Default::default()
    };
    assert_eq!(r.target(POINT { x: 92, y: 0 }), Some(Jump::Nested(3)));
    assert_eq!(r.target(POINT { x: 68, y: 0 }), Some(Jump::Child(1)));
    assert_eq!(r.target(POINT { x: -92, y: 0 }), Some(Jump::Child(1)));
}

#[test]
fn bars_only_hit_visible_rows() {
    let r = Ring {
        arcs: Vec::new(),
        outer: Vec::new(),
        unroll: 1.,
        bars: vec![(rect(10, 20, 200, 40), Jump::Nested(2))],
        ..Default::default()
    };
    assert_eq!(r.target(POINT { x: 20, y: 40 }), Some(Jump::Nested(2)));
    assert_eq!(r.target(POINT { x: 20, y: 62 }), None);
}

#[test]
fn unrolling_tracks_never_intersect() {
    for i in 0..=100 {
        let b = Bend::new(i as f32 / 100., 240., 5., 260.);
        let inner_edge = b.radius - 0.23 * b.thickness;
        let outer_edge = b.radius - 0.20 * b.thickness;
        assert!(inner_edge < outer_edge && inner_edge > 0.);
        assert!((0.0..=1.0).contains(&b.sweep));
        assert!(b.cy + b.radius <= 501.);
    }
}
