//! Elapsed-time envelopes, deliberately independent of shell visibility and renderer frame rate.
#[derive(Clone, Copy, Debug, Default)]
struct Pulse { age: Option<f32>, from: f32 }
fn smooth(x: f32) -> f32 { let t=x.clamp(0.,1.); t*t*(3.-2.*t) }
impl Pulse {
    fn value(self)->f32{
        match self.age {
            Some(t) if t < 0.145 => self.from+(1.-self.from)*smooth(t/0.145),
            Some(t) => 1.-smooth((t-0.155)/0.31),
            None => 0.,
        }
    }
    fn begin(&mut self){ self.from=self.value();self.age=Some(0.); }
    fn step(&mut self,dt:f32){ if let Some(t)=self.age {self.age=(t+dt<0.465).then_some(t+dt);} }
}
/// R11. Unlike the brief undressing pulse, a try-on lifts only while that same
/// side's loose prop is inside its anatomical target or completing the snap.
#[derive(Clone,Copy,Debug,Default)]
struct Preview { wanted:bool, value:f32, velocity:f32 }
impl Preview {
    const PEAK:f32=0.62;
    fn target(self)->f32{if self.wanted {Self::PEAK} else {0.}}
    fn moving(self)->bool{self.value!=self.target() || self.velocity!=0.}
    fn step(&mut self,dt:f32){
        let goal=self.target();
        // Exact critically damped integration preserves position AND velocity on exit/re-entry.
        let rate=if self.wanted {18.} else {13.};
        let d=self.value-goal;
        let c=self.velocity+rate*d;
        let exp=(-rate*dt).exp();
        self.value=(goal+(d+c*dt)*exp).clamp(0.,Self::PEAK);
        self.velocity=(self.velocity-rate*c*dt)*exp;
        if (self.value-goal).abs()<0.00015 && self.velocity.abs()<0.0015{
            self.value=goal;self.velocity=0.;
        }
    }
}
#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct Clock {
    off:[bool;2],
    support:f32,
    velocity:f32,
    pulse:[Pulse;2],
    preview:[Preview;2],
}
impl Clock {
    pub(in crate::ui) fn stance(&self)->f32 { self.support }
    pub(in crate::ui) fn set_equip_preview(&mut self,side:usize,active:bool){
        if let Some(p)=self.preview.get_mut(side){p.wanted=active;}
    }
    pub(in crate::ui) fn equip_preview(&self,side:usize)->bool{
        self.preview.get(side).is_some_and(|p|p.wanted)
    }
    pub(in crate::ui) fn lift(&self,side:usize)->f32 {
        // If a shoe is returned immediately after removing it, blend the two
        // envelopes without doubling the bend or abruptly canceling either.
        let pulse=self.pulse[side].value();
        pulse+(1.-pulse)*self.preview[side].value
    }
    pub(in crate::ui) fn animating(&self)->bool {
        self.support!=(if self.off==[true,true]{1.}else{0.}) || self.velocity!=0. || self.pulse.iter().any(|p|p.age.is_some()) || self.preview.iter().any(|p|p.moving())
    }
    pub(in crate::ui) fn tick(&mut self,off:[bool;2],seconds:f32){
        if !seconds.is_finite() || seconds<0. || (off==self.off && !self.animating()) {return;}
        let changed=[off[0]!=self.off[0],off[1]!=self.off[1]];
        // A menu pair action is not a request to jump with both feet. One click = one anatomical side.
        if changed[0]!=changed[1]{
            let i=usize::from(changed[1]);
            // The directed equip already has a raised foot, so don't throw it
            // upward a second time on the same JSON/native handoff frame.
            if off[i] || (!self.preview[i].wanted && self.preview[i].value<0.00015){self.pulse[i].begin();}
        }
        self.off=off;
        let dt=seconds.min(2.);
        for i in 0..2 {
            if !off[i]{self.preview[i].wanted=false;}
            self.preview[i].step(dt);
            self.pulse[i].step(dt);
        }
        // Exact critically damped spring with a constant target. Retains velocity on reversal.
        let goal=if off==[true,true]{1.}else{0.};
        let omega=9.5;
        let d=self.support-goal;
        let c=self.velocity+omega*d;
        let exp=(-omega*dt).exp();
        self.support=(goal+(d+c*dt)*exp).clamp(0.,1.);
        self.velocity=(self.velocity-omega*c*dt)*exp;
        if (self.support-goal).abs()<0.00015 && self.velocity.abs()<0.0015 {
            self.support=goal;self.velocity=0.;
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn one_shoe_keeps_tip_pose_and_only_chosen_limb_reacts(){
        let mut c=Clock::default();c.tick([true,false],0.);
        assert_eq!(c.lift(0),0.);c.tick([true,false],0.13);assert!(c.lift(0)>0.93);
        assert_eq!(c.lift(1),0.);assert_eq!(c.stance(),0.);
        c.tick([true,false],0.6);assert!(!c.animating());
        c.tick([true,true],0.016);assert!(c.stance()>0. && c.stance()<0.03);assert_eq!(c.lift(0),0.);
        c.tick([true,true],0.14);assert!(c.lift(1)>0.99);assert!(c.stance()>0.3&&c.stance()<0.65);
        c.tick([true,true],1.3);assert_eq!(c.stance(),1.);assert!(!c.animating());
        c.tick([false,true],0.016);assert!(c.stance()>0.97&&c.stance()<1.);
        c.tick([false,true],1.3);assert_eq!(c.stance(),0.);
    }
    #[test] fn preview_is_reversible_and_equip_never_double_pulses(){
        let mut a=Clock::default();a.tick([true,true],2.);
        let rest=a.stance();a.set_equip_preview(1,true);a.tick([true,true],0.);
        assert_eq!(a.lift(1),0.);
        let mut b=a.clone();for _ in 0..12{a.tick([true,true],1./60.);}
        for _ in 0..24{b.tick([true,true],1./120.);}
        assert!((a.lift(1)-b.lift(1)).abs()<1e-5 && a.lift(1)>0.5);
        assert_eq!(a.lift(0),0.);assert_eq!(a.stance(),rest);
        let at=a.lift(1);a.set_equip_preview(1,false);a.tick([true,true],0.);
        assert!((a.lift(1)-at).abs()<1e-6);
        for _ in 0..8{a.tick([true,true],1./60.);}
        assert!(a.lift(1)<at);a.set_equip_preview(1,true);
        a.tick([true,true],2.);assert!(!a.animating());let mut last=a.lift(1);
        for _ in 0..90{a.tick([true,false],1./60.);assert!(a.lift(1)<=last+1e-6);last=a.lift(1);}
        assert_eq!(a.stance(),0.);assert_eq!(last,0.);assert!(!a.animating());
    }
    #[test] fn pair_reversal_is_continuous_and_fps_independent(){
        let mut a=Clock::default();let mut b=Clock::default();
        for _ in 0..15{a.tick([true,true],1./60.);}
        for _ in 0..30{b.tick([true,true],1./120.);}
        assert!((a.stance()-b.stance()).abs()<1e-5);assert_eq!(a.lift(0)+a.lift(1),0.);
        let at=a.stance();a.tick([true,false],0.);assert!((at-a.stance()).abs()<1e-6);
        for _ in 0..30{a.tick([true,false],1./60.);}
        for _ in 0..60{b.tick([true,false],1./120.);}
        assert!((a.stance()-b.stance()).abs()<1e-5 && a.stance()<0.05);
    }
}
