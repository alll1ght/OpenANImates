//! An independent screen-space rigid prop: window coordinates are logical pixels,
//! angle is clockwise radians. A stable rest is not a hidden avatar platform.
use super::{FootTargets, Pos2, egui};
use egui::{Vec2, vec2};
use std::time::{Duration,Instant};
#[derive(Clone, Copy, Debug)]
pub(super) struct Grip { start:Pos2, offset:Vec2, moved:bool, from_foot:bool }
#[derive(Debug)]
pub(super) struct Outline { pivot:Vec2, hull:Vec<Vec2>, inertia:f32 }
fn cross(a:Vec2,b:Vec2)->f32{a.x*b.y-a.y*b.x}
fn turn(r:Vec2,s:f32,c:f32)->Vec2{vec2(c*r.x-s*r.y,s*r.x+c*r.y)}
impl Outline{
    pub fn from_bgra(size:[usize;2], rgba:&[u8], scale:f32)->Option<Self>{
        let [w,h]=size;
        if w==0 || h==0 || rgba.len()!=w.checked_mul(h)?.checked_mul(4)? || !scale.is_finite() || scale<=0.{return None;}
        let pivot=vec2(w as f32*0.5/scale,h as f32*0.5/scale);
        let mut pts=Vec::with_capacity(h*4);
        let mut inertia=0.;let mut mass=0.;
        for y in 0..h{
            let mut first=w;let mut last=0;
            for x in 0..w{
                let a=rgba[(y*w+x)*4+3]; if a<=8{continue;}
                first=first.min(x);last=last.max(x+1);
                let r=vec2(x as f32+0.5,y as f32+0.5)/scale-pivot;
                inertia+=r.length_sq()*a as f32;mass+=a as f32;
            }
            if first<last {for px in [first,last]{for py in [y,y+1]{pts.push(vec2(px as f32,py as f32)/scale-pivot);}}}
        }
        if pts.is_empty(){return None;}
        pts.sort_by(|a,b|a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));pts.dedup();
        let mut hull=Vec::new();
        for rev in [false,true]{
            let at=hull.len();
            for ix in 0..pts.len(){
                let p=pts[if rev{pts.len()-1-ix}else{ix}];
                while hull.len()>=at+2{let n=hull.len();if cross(hull[n-1]-hull[n-2],p-hull[n-1])>0.{break;}hull.pop();}
                hull.push(p);
            }
            hull.pop();
        }
        Some(Self{pivot,hull,inertia:(inertia/mass.max(1.)).max(4.)})
    }
    fn support(&self,angle:f32)->Vec2{
        let (s,c)=angle.sin_cos();let mut lo=f32::INFINITY;let mut hi=f32::NEG_INFINITY;let mut bottom=f32::NEG_INFINITY;
        for &p in &self.hull{let p=turn(p,s,c);
            if p.y>bottom+0.01{bottom=p.y;lo=p.x;hi=p.x;}
            else if (p.y-bottom).abs()<=0.01{lo=lo.min(p.x);hi=hi.max(p.x);bottom=bottom.max(p.y);}
        }
        vec2((lo+hi)*0.5,bottom)
    }
}
#[derive(Debug)]
pub(super) struct ShoeMotion {
    pub pos:Pos2,pub sole:f32,pub grip:Option<Grip>,pub desktop_y:f32,
    pub angle:f32, v:Vec2, spin:f32,outline:Option<Outline>, history:std::collections::VecDeque<(Instant,Pos2)>,
    asleep:bool, accumulator:f32, was_thrown:bool,
}
impl ShoeMotion{
    // A held shoe remains exactly on the cursor. Only a *released* flick is
    // attenuated; threshold and raw speed cap are in cursor units (logical px/s).
    const THROW_TRANSFER: f32 = 0.70;
    const MAX_CURSOR_SPEED: f32 = 2200.;
    const RELEASE_SPIN_LIMIT: f32 = 18. * Self::THROW_TRANSFER;
    // desktop_y is historical top-left position at angle zero; the boundary itself
    // remains desktop_y + sole at all angles. Outline support handles rotated shoes.
    pub fn new(pos:Pos2,sole:f32,desktop_y:f32)->Self{
        Self{pos,sole,desktop_y,grip:None,angle:0.,v:Vec2::ZERO,spin:0.,outline:None,history:Default::default(),asleep:false,accumulator:0.,was_thrown:false}
    }
    pub fn with_outline(mut self,shape:Outline)->Self{self.outline=Some(shape);self}
    pub(super) fn reshape(&mut self,outline:Outline,sole:f32,ratio:f32){
        let floor=self.desktop_y+self.sole;
        let bottom=self.bottom();
        let pivot=self.pivot();
        if let Some(g)=self.grip.as_mut(){
            let next=outline.pivot+(g.offset-pivot)*ratio;
            self.pos+=g.offset-next;
            g.offset=next;
        }else{
            self.pos+=pivot-outline.pivot;
        }
        self.sole=sole; self.desktop_y=floor-sole; self.outline=Some(outline);
        if self.grip.is_none(){
            let correction=if self.asleep {bottom-self.bottom()}else{(floor-self.bottom()).min(0.)};
            self.pos.y+=correction;
        }
    }
    fn pivot(&self)->Vec2{self.outline.as_ref().map_or(vec2(self.sole*0.5,self.sole*0.5),|h|h.pivot)}
    fn contact(&self)->Vec2{self.outline.as_ref().map_or(vec2(0.,self.sole-self.pivot().y),|h|h.support(self.angle))}
    pub fn bottom(&self)->f32{self.pos.y+self.pivot().y+self.contact().y}
    pub fn active(&self)->bool{!self.asleep||self.grip.is_some()}
    pub fn set_floor(&mut self,world_y:f32){if (world_y-self.sole-self.desktop_y).abs()>0.05{self.asleep=false;}self.desktop_y=world_y-self.sole;}
    fn clear(&mut self){self.v=Vec2::ZERO;self.spin=0.;self.asleep=false;self.accumulator=0.;self.was_thrown=false;self.history.clear();}
    pub fn intentional_return(&self,pt:Pos2)->bool{
        self.grip.is_some_and(|g|g.moved || pt.distance(g.start)>=4.)
    }
    pub fn press_at(&mut self,pt:Pos2,t:Instant){if self.grip.is_none(){
        self.clear();self.grip=Some(Grip{start:pt,offset:pt-self.pos,moved:false,from_foot:false});self.history.push_back((t,pt));
    }}
    #[cfg(test)] pub fn press(&mut self,p:Pos2){self.press_at(p,Instant::now())}
    pub fn carry_from_foot(&mut self,pt:Pos2,texel:Vec2){
        self.clear();self.pos=pt-texel;self.grip=Some(Grip{start:pt,offset:texel,moved:false,from_foot:true});self.history.push_back((Instant::now(),pt));
    }
    pub fn drag_at(&mut self,pt:Pos2,now:Instant){
        let Some(g)=self.grip.as_mut() else{return};
        g.moved|=pt.distance(g.start)>=4.; self.pos=pt-g.offset;
        // Keep real timestamped points, not frame-to-frame polling duplicates.
        if self.history.back().is_some_and(|(t,p)|*p==pt||now<*t){return;}
        while self.history.len()>1 && self.history.get(1).is_some_and(|(t,_)|now.saturating_duration_since(*t)>Duration::from_millis(85)){self.history.pop_front();}
        if let Some((t,_))=self.history.back(){if now.saturating_duration_since(*t)>Duration::from_millis(125){self.history.clear();}}
        if self.history.len()>=40{self.history.pop_front();}
        self.history.push_back((now,pt));
    }
    pub fn drag(&mut self,p:Pos2){self.drag_at(p,Instant::now())}
    pub fn release_at(&mut self,pt:Pos2,targets:FootTargets,allow_equip:bool,now:Instant)->bool{
        self.drag_at(pt,now);
        let Some(g)=self.grip.take() else{return false;};
        if allow_equip&&((g.from_foot&&!g.moved)||(g.moved&&targets.contains(pt))){return true;}
        if g.moved && self.history.len()>=2{
            let (last_t,last)=*self.history.back().unwrap();
            let (first_t,first)=self.history.iter().copied().find(|(t,_)|last_t.saturating_duration_since(*t)<=Duration::from_millis(105)).unwrap();
            let dt=last_t.saturating_duration_since(first_t).as_secs_f32();
            let fresh=(1.-(now.saturating_duration_since(last_t).as_secs_f32()-0.025).max(0.)/0.085).clamp(0.,1.);
            if dt>=0.004 {let mut v=(last-first)*(fresh/dt);let speed=v.length();
                if speed>35.{
                    v*=Self::THROW_TRANSFER * (Self::MAX_CURSOR_SPEED/speed).min(1.);
                    self.v=v;self.was_thrown=true;
                    let arm=g.offset-self.pivot();
                    let i=self.outline.as_ref().map_or(self.sole.max(8.).powi(2)*0.32,|h|h.inertia);
                    self.spin=(cross(arm,v)*0.55/(i+arm.length_sq()*0.4)).clamp(-Self::RELEASE_SPIN_LIMIT,Self::RELEASE_SPIN_LIMIT);
                }
            }
        }
        self.history.clear();false
    }
    pub fn release(&mut self,p:Pos2,t:FootTargets,a:bool)->bool{self.release_at(p,t,a,Instant::now())}
    pub fn cancel(&mut self)->bool{if let Some(g)=self.grip.take(){self.clear();return g.from_foot;}false}
    pub fn constrain_x(&mut self,left:f32,right:f32){
        let x=self.pos.x.clamp(left,right.max(left));if (x-self.pos.x).abs()>1e-4{
            self.pos.x=x;if (x<=left&&self.v.x<0.)||(x>=right&&self.v.x>0.){self.v.x *= -0.27;self.spin *= 0.70;}
        }
    }
    pub fn tick(&mut self,secs:f32){
        if self.grip.is_some()||self.asleep{return;}
        const H:f32=1./120.; self.accumulator+=secs.clamp(0.,0.1);
        while self.accumulator+1e-7>=H{
            self.accumulator=(self.accumulator-H).max(0.);self.pos+=self.v*H+vec2(0.,825.*H*H);
            self.v.y+=1650.*H;self.v.x*=(-0.28*H).exp();self.angle=(self.angle+self.spin*H).rem_euclid(std::f32::consts::TAU);self.spin*=(-0.65*H).exp();
            let r=self.contact();let floor=self.desktop_y+self.sole;
            let penetration=(self.pos.y+self.pivot().y+r.y)-floor;
            if penetration>=0.{
                self.pos.y=floor-(self.pivot().y+r.y);
                let i=self.outline.as_ref().map_or((self.sole.max(8.)*0.5).powi(2),|o|o.inertia);
                let contact_v=self.v.y+self.spin*r.x;
                if contact_v>0. {
                    let bounce=if contact_v>95.{0.25}else{0.};
                    // Off-centre ground contact transfers momentum about the visible
                    // silhouette. A calm straight drop doesn't get artificial spin.
                    let lever=if self.was_thrown{r.x}else{0.};
                    let j=-(1.+bounce)*contact_v/(1.+lever*lever/i);
                    self.v.y+=j; self.spin+=lever*j/i;
                    let slip=self.v.x-self.spin*r.y;
                    let jt=(-slip/(1.+r.y*r.y/i)).clamp(-j.abs()*0.50,j.abs()*0.50);
                    self.v.x+=jt;if self.was_thrown{self.spin-=r.y*jt/i;}
                }
                self.spin*=(-6.*H).exp();self.v.x*=(-4.*H).exp();
                if self.v.length()<19. && self.spin.abs()<0.5{
                    self.v=Vec2::ZERO;self.spin=0.;self.asleep=true;self.accumulator=0.;break;
                }
            }
            self.spin=self.spin.clamp(-24.,24.);
        }
    }
}
#[cfg(test)] mod motion_tests{
    use super::*;
    fn shoe()->ShoeMotion{
        let mut p=vec![0;64*64*4];for y in 24..40 {for x in 6..54{p[(y*64+x)*4+3]=255;}}
        let shape=Outline::from_bgra([64,64],&p,1.).unwrap();ShoeMotion::new(egui::pos2(16.,20.),40.,460.).with_outline(shape)
    }
    #[test] fn flick_keeps_pointer_velocity_rolls_bounces_and_sleeps_on_rotated_alpha(){
        let mut m=shoe();let t=Instant::now();let p=m.pos+vec2(17.,25.);m.press_at(p,t);
        for n in 1..=4{m.drag_at(p+vec2(9.,-4.)*n as f32,t+Duration::from_millis(n*10));}
        let pt=p+vec2(36.,-16.);assert_eq!(m.pos+vec2(17.,25.),pt);m.release_at(pt,Default::default(),false,t+Duration::from_millis(42));
        assert!((m.v.x-630.).abs()<0.05 && (m.v.y+280.).abs()<0.05 && m.spin.abs()>1.);
        let ox=m.pos.x;let mut hit=false;
        // An off-centre impact can give most of the impulse to spin. The
        // centre need not reverse its vertical velocity for the hull to rebound.
        for _ in 0..1200{let before=m.v.y;m.tick(1./120.);
            if (m.bottom()-500.).abs()<0.03 && before-m.v.y>70.{hit=true;}
            assert!(m.bottom()<=500.03);}
        assert!(hit&&m.pos.x>ox+20.&&m.angle.abs()>0.1&&m.asleep, "state={m:?} hit={hit}");
        assert!((m.bottom()-500.).abs()<0.02);
        let resting=(m.pos,m.angle);m.tick(0.1);assert_eq!(resting,(m.pos,m.angle));
        m.set_floor(560.);m.tick(0.03);assert!(m.bottom()>500.);
    }
    #[test] fn centered_drop_keeps_real_rebound_without_inventing_spin(){
        let mut m=shoe();let mut rebounded=false;
        for _ in 0..240 {
            let before=m.v.y;m.tick(1./120.);
            if before>95. && m.v.y<0. {
                // Impulse is applied after one 120-Hz gravity step.
                let restitution=-m.v.y/(before+1650./120.);
                assert!((restitution-0.25).abs()<0.002);rebounded=true;
            }
        }
        assert!(rebounded&&m.asleep&&m.spin==0.&&m.angle==0.);
    }
    #[test] fn same_real_flick_travels_less_than_r9_and_is_frame_rate_independent(){
        // Identical 900/-400 px/s pointer flick and alpha shape in R9: 883.62
        // horizontal logical pixels from release to rest; peak rise 48.48.
        fn run(hz:u32)->(f32,f32){
            let mut m=shoe();let t=Instant::now();let p=m.pos+vec2(17.,25.);m.press_at(p,t);
            for n in 1..=4 {m.drag_at(p+vec2(9.,-4.)*n as f32,t+Duration::from_millis(n*10));}
            m.release_at(p+vec2(36.,-16.),Default::default(),false,t+Duration::from_millis(42));
            assert!((m.spin-12.6).abs()<0.01);
            let origin=m.pos;let mut apex=m.pos.y;
            for _ in 0..hz*5 {m.tick(1./hz as f32);apex=apex.min(m.pos.y);}
            assert!(m.asleep && (m.bottom()-500.).abs()<0.03);
            (m.pos.x-origin.x,origin.y-apex)
        }
        let (distance,rise)=run(120);
        assert!((0.63..0.73).contains(&(distance/883.62)), "distance={distance}");
        assert!((0.46..0.53).contains(&(rise/48.48)), "rise={rise}");
        for hz in [30,60,240]{let (d,a)=run(hz);assert!((d-distance).abs()<0.1&&(a-rise).abs()<0.25);}
    }
    #[test] fn a_fast_swipe_is_capped_only_after_releasing_the_grip(){
        let mut m=shoe();let t=Instant::now();let offset=vec2(17.,25.);
        let p=m.pos+offset;let end=p+vec2(300.,0.);m.press_at(p,t);
        m.drag_at(end,t+Duration::from_millis(40));
        assert_eq!(m.pos+offset,end);
        m.release_at(end,Default::default(),false,t+Duration::from_millis(42));
        assert!((m.v.x-1540.).abs()<0.05 && m.v.y==0.);
    }
    #[test] fn hold_still_then_release_cancels_momentum_and_never_uses_an_avatar_floor(){
        let mut m=shoe();let t=Instant::now();let p=m.pos+vec2(4.,4.);
        m.press_at(p,t);m.drag_at(p+vec2(55.,0.),t+Duration::from_millis(35));
        m.release_at(p+vec2(55.,0.),Default::default(),false,t+Duration::from_millis(400));
        assert_eq!((m.v,m.spin),(Vec2::ZERO,0.));let x=m.pos.x;
        for _ in 0..600{m.tick(1./120.);}assert_eq!((m.pos.x,m.bottom()),(x,500.));
    }
    #[test] fn rotated_alpha_support_is_not_the_padding_or_original_bottom(){
        let mut m=shoe();assert_eq!(m.bottom()-m.pos.y,40.);
        m.angle=std::f32::consts::FRAC_PI_2;assert!((m.bottom()-m.pos.y-54.).abs()<0.001);
    }
}
