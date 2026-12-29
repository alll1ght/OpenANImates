use super::{rig, scene::{Model, Projected, View}, App, AvatarSelection};
use crate::Target;
use eframe::egui::{self, Color32, Rect};
use std::{path::Path, time::{Duration, Instant}};

pub(super) fn same_file(a: &Path,b: &Path) -> bool {
    a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a,b)|a==b)
}

pub(super) fn package_contains(pkg:&crate::avatar::Package,file:&Path)->bool {
    pkg.asset.iter().chain(pkg.wardrobe.outfits.iter().flat_map(|o|o.asset.iter().chain(o.hair_assets.values())))
        .any(|asset|same_file(asset,file))
}

fn selection_label(s:&AvatarSelection)->String {
    match s {
        AvatarSelection::File(p)|AvatarSelection::Package(p)=>p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(),
        AvatarSelection::Outfit=>super::i18n::tr("наряд").into_owned(),
        AvatarSelection::Previous=>super::i18n::tr("предыдущая модель").into_owned(),
    }
}
pub(super) struct Status {
    message: String,
    error: bool,
}

impl Status {
    fn loading(s: &AvatarSelection) -> Self {
        Self {
            message: format!("{}: {}", super::i18n::tr("Загрузка"), selection_label(s)),
            error: false,
        }
    }

    fn finished(label: &str, result: Result<(), String>) -> Self {
        match result {
            Ok(()) => Self {
                message: format!("{}: {label}", super::i18n::tr("Модель загружена")),
                error: false,
            },
            Err(e) => Self {
                message: format!("{} {label}: {e}", super::i18n::tr("Не удалось загрузить")),
                error: true,
            },
        }
    }

    // Keep the latest result available even when settings were closed during loading.
    pub(super) fn show_in_settings(&self, ui: &mut egui::Ui) -> bool {
        if self.error {
            ui.colored_label(Color32::from_rgb(255, 182, 175), &self.message);
            ui.small_button(super::i18n::tr("Скрыть ошибку загрузки")).clicked()
        } else {
            ui.horizontal_top(|ui| {
                let dismiss = ui.small_button("×").clicked();
                ui.add(egui::Label::new(&self.message).wrap());
                dismiss
            }).inner
        }
    }
}

fn covered_or_timeout(covered_at:Option<f64>,now:f64,wait:Duration)->bool {
    covered_at.is_some_and(|at|now>at)||wait>=Duration::from_millis(750)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Motion {
    crouch: [f32; 4],
    raise: [f32; 2],
    wrist_follow: [f32; 4],
    pub(super) reveal: [f32; 2],
    panel_width_scale: f32,
    pub(super) depth: f32,
    lean_degrees: f32,
    turn_degrees: f32,
}

impl Motion {
    fn arm_lift(&self, time: f32) -> f32 {
        rig::task_anim::ease(time, self.raise[0], self.raise[1])
    }

    fn panel_top(&self, time: f32, bounds: Rect, wrist_y: Option<f32>) -> f32 {
        let top = egui::lerp(bounds.bottom()..=bounds.top(), self.arm_lift(time));
        let Some(wrist_y) = wrist_y else { return top };
        let phase = (time - self.raise[0]) / (self.raise[1] - self.raise[0]);
        let follow = rig::task_anim::envelope(phase, self.wrist_follow);
        egui::lerp(top..=wrist_y.clamp(bounds.top(), bounds.bottom()), follow)
    }

    pub(super) fn torso_pitch(&self, dip: f32, raise: f32) -> f32 {
        self.lean_degrees.to_radians() * dip - 0.045 * raise
    }

    pub(super) fn pose(&self, time: f32) -> (f32, f32, f32) {
        // Cubic smoothstep follows the normalized pelvis height in Quaternius' crouch clips.
        let progress = |start: f32, end: f32| {
            let u = ((time - start) / (end - start)).clamp(0., 1.);
            u * u * (3. - 2. * u)
        };
        let [start, bottom, push, standing] = self.crouch;
        let dip = progress(start, bottom) * (1. - progress(push, standing));
        let [show, clear] = self.reveal;
        let toss = rig::task_anim::envelope(time, [self.raise[1], show, show, show + 0.30]);
        let raise = self.arm_lift(time) * (1. - 0.24 * toss)
            * (1. - progress(clear - 0.12, clear + 0.53));
        (dip, raise, self.turn_degrees.to_radians() * dip)
    }
}

pub(super) struct Change {
    target: Option<AvatarSelection>,
    next: Option<AvatarSelection>,
    time: f32,
    covered_at: Option<f64>,
    cover_wait: Option<Instant>,
    bounds: Rect,
    wrist_y: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_change_does_not_replace_unrelated_settings_notice() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::default();
        let ctx = egui::Context::default();
        app.notice = "unrelated".to_owned();
        app.request_avatar_change(&ctx, AvatarSelection::File(dir.path().join("missing.vrm")));
        app.avatar_change.as_mut().unwrap().covered_at = Some(-1.);
        app.tick_avatar_change(&ctx, 10.);
        assert!(app.avatar_status.as_ref().is_some_and(|s| s.error));
        app.avatar_status = None;
        assert_eq!(app.notice, "unrelated");
    }

    #[test]
    fn stalled_cover_has_a_bounded_wait() {
        assert!(!covered_or_timeout(None,0.,Duration::from_millis(749)));
        assert!(covered_or_timeout(None,0.,Duration::from_millis(750)));
        assert!(!covered_or_timeout(Some(1.),1.,Duration::ZERO));
        assert!(covered_or_timeout(Some(1.),1.01,Duration::ZERO));
    }
    #[test]
    fn file_membership_does_not_match_unrelated_sibling_or_basename() {
        let d=tempfile::tempdir().unwrap();
        let base=d.path().join("base.vrm");let other=d.path().join("other.vrm");
        std::fs::write(&base,b"x").unwrap();std::fs::write(&other,b"x").unwrap();
        let pkg=crate::avatar::Package{asset:Some(base.clone()),wardrobe:std::sync::Arc::new(crate::wardrobe::Wardrobe::preset(false))};
        assert!(package_contains(&pkg,&base));assert!(!package_contains(&pkg,&other));
        assert!(!same_file(&base,&d.path().join("missing.vrm")));
    }
    #[test]
    fn headless_avatar_selection_keeps_old_model_on_invalid_file_and_can_retry() {
        let d=tempfile::tempdir().unwrap();
        let a=d.path().join("first.obj");let b=d.path().join("second.obj");
        std::fs::write(&a,"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        std::fs::write(&b,"v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
        let bad=d.path().join("invalid.vrm");std::fs::write(&bad,b"not a VRM").unwrap();
        let mut app=App::default();let ctx=egui::Context::default();
        app.select_avatar(&ctx,AvatarSelection::File(a.clone())).unwrap();
        assert_eq!(app.loaded_path,a.to_string_lossy());assert!(app.mesh.is_some());
        assert!(app.select_avatar(&ctx,AvatarSelection::File(bad)).is_err());
        assert_eq!(app.loaded_path,a.to_string_lossy());assert_eq!(app.saved.selected_asset(&app.state),Some(a.as_path()));
        app.select_avatar(&ctx,AvatarSelection::File(b.clone())).unwrap();
        assert_eq!(app.loaded_path,b.to_string_lossy());
        app.select_avatar(&ctx,AvatarSelection::File(b.clone())).unwrap();
        assert_eq!(app.loaded_path,b.to_string_lossy());
    }
    #[test]
    fn panel_tracks_the_posed_wrists_and_covers_the_silhouette_at_the_apex() {
        let motion = rig::task_anim::avatar_change_motion();
        let bounds = Rect::from_min_max(egui::pos2(0., 20.), egui::pos2(100., 300.));
        let [start, end] = motion.raise;
        let middle = (start + end) * 0.5;
        assert_eq!(motion.panel_top(start, bounds, Some(230.)), bounds.bottom());
        for wrist_y in [170., 90.] {
            assert_eq!(motion.panel_top(middle, bounds, Some(wrist_y)), wrist_y);
        }
        assert_eq!(motion.panel_top(end, bounds, Some(65.)), bounds.top());
        assert_eq!(motion.panel_top(end, bounds, None), bounds.top());
    }
}

impl Change {
    fn new(target: AvatarSelection) -> Self {
        Self { target: Some(target), next: None, time: 0., covered_at: None, cover_wait: None, bounds: Rect::NOTHING, wrist_y: None }
    }

    pub(super) fn update_geometry(&mut self, model: &Model, view: View, faces: &[Projected]) {
        // Keep the first silhouette throughout the swap, even when the new rig is larger.
        let motion = rig::task_anim::avatar_change_motion();
        if !self.bounds.is_positive() {
            for (_, triangle, ..) in faces {
                for &p in triangle { self.bounds.extend_with(p); }
            }
        }
        if self.time < motion.reveal[1] {
            let left = model.anchor(Target::LeftHand);
            let right = model.anchor(Target::RightHand);
            let wrists = match (left, right) {
                (Some(l), Some(r)) => Some((l + r) * 0.5),
                _ => left.or(right),
            };
            self.wrist_y = wrists.map(|p| view.center.y - (view.rot() * p).y * view.scale);
        } else {
            self.wrist_y = None;
        }
    }

    pub(super) fn paint(&mut self, painter: &egui::Painter, stage: Rect) {
        if !self.bounds.is_positive() { self.bounds = stage; }
        self.paint_panel(painter,stage,self.bounds,self.wrist_y);
    }

    fn paint_panel(&mut self, painter: &egui::Painter, stage: Rect, bounds: Rect, wrist_y: Option<f32>) {
        let motion = rig::task_anim::avatar_change_motion();
        let leave = rig::task_anim::ease(self.time, motion.reveal[0], motion.reveal[1]);
        if self.time <= motion.raise[0] || leave >= 1. { return; }
        let bounds = bounds.expand(5.);
        let margin = bounds.width() * (motion.panel_width_scale - 1.) * 0.5;
        let bounds = bounds.expand2(egui::vec2(margin, 0.));
        let offset = if self.time < motion.raise[1] {
            let mut travel = bounds;
            travel.max.y = stage.bottom().max(bounds.bottom());
            motion.panel_top(self.time, travel, wrist_y) - bounds.top()
        } else {
            let exit = stage.top().min(bounds.top());
            let mut bottom = egui::lerp(bounds.bottom()..=exit, leave);
            if let Some(y) = wrist_y {
                let grip = rig::task_anim::envelope(leave, [0., 0.38, 0.64, 1.]);
                bottom = egui::lerp(bottom..=y.clamp(exit, bounds.bottom()), grip);
            }
            bottom - bounds.bottom()
        };
        let panel = bounds.translate(egui::vec2(0., offset));
        painter.with_clip_rect(stage).rect_filled(panel, 0., Color32::BLACK);
        self.acknowledge_frame(painter.ctx());
    }

    fn acknowledge_frame(&mut self, ctx: &egui::Context) {
        let motion = rig::task_anim::avatar_change_motion();
        if self.time >= motion.raise[1] && self.target.is_some() && !ctx.will_discard() {
            self.covered_at.get_or_insert_with(|| ctx.input(|i| i.time));
        }
    }
}

impl App {
    pub(super) fn request_avatar_change(&mut self, ctx: &egui::Context, target: AvatarSelection) {
        self.avatar_status = Some(Status::loading(&target));
        match &mut self.avatar_change {
            Some(change) if change.target.is_some() => change.target = Some(target),
            Some(change) => change.next = Some(target),
            None => self.avatar_change = Some(Change::new(target)),
        }
        self.menu = None;
        ctx.request_repaint();
    }

    pub(super) fn tick_avatar_change(&mut self, ctx: &egui::Context, dt: f32) {
        let Some(mut change) = self.avatar_change.take() else { return };
        let motion = rig::task_anim::avatar_change_motion();
        if change.target.is_some() {
            change.time = (change.time + dt).min(motion.raise[1]);
            // The outgoing avatar must actually paint a covered frame before a blocking load.
            if change.time >= motion.raise[1] {
                let wait=change.cover_wait.get_or_insert_with(Instant::now).elapsed();
                if covered_or_timeout(change.covered_at,ctx.input(|i|i.time),wait) {
                    if let Some(target)=change.target.take() {
                        let label=selection_label(&target);
                        let result=self.select_avatar(ctx,target);
                        match &result {
                            Ok(()) => self.switching = None,
                            Err(error) => eprintln!("{} {label}: {error}", super::i18n::tr("Не удалось загрузить")),
                        }
                        self.avatar_status=Some(Status::finished(&label,result));
                        // Continue revealing the old model on failure as well.
                    }
                }
            }
        } else {
            change.time += dt;
        }
        let active = change.time < motion.reveal[1] + 0.68;
        self.state.avatar_swap_time = active.then_some(change.time);
        self.avatar_change = if active { Some(change) } else {
            change.next.map(|next|{self.avatar_status=Some(Status::loading(&next));Change::new(next)})
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}
