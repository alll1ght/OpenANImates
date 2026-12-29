//! Small, read-only snapshot of the authored material for an isolated 2D shoe prop.
//! This shares parsed GPU material definitions, not a crop of the desktop. It is
//! not a reproduction of scene shadow maps, bloom, outlines, or a full 3D prop.
use super::{Assets,Face,MapRef,Material};
use glam::{Vec2, Vec3, Vec4};
use std::{collections::HashMap,sync::Arc};

#[derive(Default)]
pub(crate) struct PropPaint {
    owner: Option<Arc<Assets>>,
    #[cfg(test)]
    omit:u8,
    images: HashMap<usize,image::RgbaImage>,
}
impl PropPaint {
    pub(crate) fn prepare(owner:&Arc<Assets>, parts:&[usize])->Self {
        let mut out=Self{owner:Some(owner.clone()),..Default::default()};
        let guard=owner.images.lock().unwrap();
        let Some(source)=guard.as_ref() else{return out};
        // Only the base and active auxiliary maps used by classified shoe pieces.
        // Deterministic limit independent of the number of primitives sharing a texture.
        let mut budget=8*1024*1024usize;
        for &slot in &[0,1,2,10] {
            for &part in parts {
                let Some(m)=owner.materials.get(part) else{continue};
                let Some(map)=m.maps[slot] else{continue};
                if out.images.contains_key(&map.image){continue;}
                let Some(img)=source.get(&map.image) else{continue};
                let (w,h)=img.dimensions();if w==0||h==0{continue;}
                let limit=if slot==0{512.}else{256.};
                let ratio=(limit/w.max(h) as f32).min(1.0);
                let (nw,nh)=((w as f32*ratio).round().max(1.) as u32,(h as f32*ratio).round().max(1.) as u32);
                let cost=nw as usize*nh as usize*4;if cost>budget{continue;}
                // Bilinear sample directly at thumbnail texel centres; bounded work even for
                // very large source images; no full-size duplicate retained.
                let mini=image::RgbaImage::from_fn(nw,nh,|x,y|{
                    let q=Vec2::new((x as f32+0.5)/nw as f32,(y as f32+0.5)/nh as f32);
                    let v=sample_rgba(img,q,0);image::Rgba(v.to_array().map(|k|(k*255.).round() as u8))
                });
                out.images.insert(map.image,mini);budget-=cost;
            }
        }
        out
    }
    #[cfg(test)]
    pub(crate) fn test_omit(&mut self, bits:u8){self.omit=bits;}
    #[cfg(test)]
    pub(crate) fn test_info(&self,part:usize)->Option<([Option<usize>;3],[f32;3])>{
        let m=self.owner.as_ref()?.materials.get(part)?;
        let maps=[0,10,1].map(|slot|m.maps[slot].filter(|k|self.images.contains_key(&k.image)).map(|k|k.image));
        Some((maps,m.profile?.rim_color))
    }
    #[inline] fn enabled(&self,_bit:u8)->bool {
        #[cfg(test)] {return self.omit&_bit==0;}
        #[cfg(not(test))] {true}
    }
    fn sample(&self, map:Option<MapRef>,uv:Vec2,default:Vec4)->Vec4{
        map.and_then(|m|self.images.get(&m.image).map(|p|sample_rgba(p,uv,m.sampler))).unwrap_or(default)
    }
    pub(crate) fn face(&self, tag:Face, coords:[Vec3;3], smooth:[Vec3;3], base_uv:[Vec2;3])->Option<PropFace<'_>>{
        let mat=self.owner.as_ref()?.materials.get(tag.part)?;
        // Do not turn a missing albedo into a white shoe if the per-model budget was hit.
        if mat.maps[0].is_some_and(|m|!self.images.contains_key(&m.image)){return None;}
        let uv=|index:usize| {
            let raw=tag.ids.map(|i|mat.uv[index].get(i).copied());
            match raw {
                [Some(a),Some(b),Some(c)]=>tag.blend.map_or([a,b,c],|blend|blend.map(|w|a*w.x+b*w.y+c*w.z)),
                _=>base_uv,
            }
        };
        let norm_uv=uv(4);let du=norm_uv[1]-norm_uv[0];let dv=norm_uv[2]-norm_uv[0];
        let dp=coords[1]-coords[0];let dq=coords[2]-coords[0];let det=du.perp_dot(dv);
        let (tan,bit)=if det.abs()>1e-10{((dp*dv.y-dq*du.y)/det,(dq*du.x-dp*dv.x)/det)}else{(Vec3::ZERO,Vec3::ZERO)};
        let back=dp.cross(dq).z<0.;
        let geom=dp.cross(dq).normalize_or_zero();
        let normals=smooth.map(|n| if n.length_squared()>1e-8{n}else{geom}).map(|n|if back{-n}else{n});
        if back&&!mat.double{return None;} // Caller uses matching GPU cull mode below.
        Some(PropFace{paint:self,mat,base_uv,mask_uv:uv(0),norm_uv,tan,bit,normals})
    }
    pub(crate) fn culls(&self, tag:Face, geom_z:f32)->bool{
        geom_z<0. && self.owner.as_ref().and_then(|a|a.materials.get(tag.part)).is_some_and(|m|!m.double)
    }
}
fn sample_rgba(img:&image::RgbaImage, uv:Vec2, sampler:usize)->Vec4 {
    let (w,h)=img.dimensions();
    let wrap=|v:i32,n:i32,mode:usize|->u32{
        (match mode{1=>v.rem_euclid(n),2=>{let k=v.rem_euclid(n*2);if k<n{k}else{2*n-1-k}},_=>v.clamp(0,n-1)}) as u32
    };
    let get=|x:i32,y:i32| Vec4::from_array(img.get_pixel(wrap(x,w as i32,sampler%3),wrap(y,h as i32,(sampler/3)%3)).0.map(|q|q as f32/255.));
    let px=uv.x*w as f32-0.5;let py=uv.y*h as f32-0.5;
    if sampler/9>0{return get((px+0.5).floor() as i32,(py+0.5).floor() as i32);}
    let x=px.floor() as i32;let y=py.floor() as i32;
    get(x,y).lerp(get(x+1,y),px-px.floor()).lerp(get(x,y+1).lerp(get(x+1,y+1),px-px.floor()),py-py.floor())
}
fn smooth(lo:f32,hi:f32,x:f32)->f32{
    if hi<=lo{return if x>=lo{1.}else{0.};}
    let t=((x-lo)/(hi-lo)).clamp(0.,1.);t*t*(3.-2.*t)
}
pub(crate) struct PropFace<'a>{
    paint:&'a PropPaint, mat:&'a Material, base_uv:[Vec2;3],mask_uv:[Vec2;3],norm_uv:[Vec2;3],
    tan:Vec3,bit:Vec3,normals:[Vec3;3],
}
impl PropFace<'_>{
    pub(crate) fn bgra(&self,u:f32,v:f32,vertex:[u8;4])->[u8;4] {
        let w=1.-u-v;let uv=|xs:&[Vec2;3]|xs[0]*w+xs[1]*u+xs[2]*v;
        let m=self.mat;
        let tex=self.paint.sample(m.maps[0],uv(&self.base_uv),Vec4::ONE);
        let alpha=match m.mode{0=>1.,1=>if tex.w*m.alpha>=m.cutoff{1.}else{0.},_=>tex.w*m.alpha};
        if alpha<=0.{return [0;4];}
        let base=tex.truncate()*Vec3::from_array([vertex[0],vertex[1],vertex[2]].map(|q|q as f32/255.));
        let mut n=(self.normals[0]*w+self.normals[1]*u+self.normals[2]*v).normalize_or_zero();
        if m.normal_scale!=0. && m.maps[10].is_some() && self.tan.length_squared()>1e-12 {
            let tn=(self.tan-n*self.tan.dot(n)).normalize_or_zero();
            if tn.length_squared()>0.5{
                let b=n.cross(tn)*n.cross(tn).dot(self.bit).signum();
                let t=self.paint.sample(m.maps[10],uv(&self.norm_uv),Vec4::new(0.5,0.5,1.,1.)).truncate()*2.-Vec3::ONE;
                n=(tn*t.x*m.normal_scale+b*t.y*m.normal_scale+n*t.z).normalize_or_zero();
            }
        }
        let light=Vec3::new(-0.4,0.7,0.8).normalize();let d=n.dot(light);
        let mut rgb=base*(0.69+0.31*d.max(0.));
        if let Some(t)=&m.toon {
            let band=smooth(t.threshold-t.softness*0.5,t.threshold+t.softness*0.5,d);
            rgb=base*Vec3::from_array(t.shadow_color).lerp(Vec3::ONE,band);
            let default_skin=t.skin.as_ref();
            let rim=m.profile.map(|p|(p.rim_color,p.rim_intensity,p.rim_base_mix))
               .or_else(||default_skin.map(|s|(s.rim_color,s.rim_intensity,s.rim_base_mix)));
            if let Some((col,strength,mix))=rim.filter(|_|self.paint.enabled(1)) {
                let (th,soft)=default_skin.map_or((0.65,0.1),|s|(s.rim_threshold,s.rim_softness));
                rgb+=Vec3::from_array(col)*strength*smooth(th-soft*0.5,th+soft*0.5,1.-n.z.max(0.))*Vec3::ONE.lerp(base,mix.clamp(0.,1.));
            }
            if m.maps[1].is_some() && self.paint.enabled(2){
                let a=&t.additive_matcap;let mask=self.paint.sample(m.maps[2],uv(&self.mask_uv),Vec4::ONE).x;
                let mask=if a.invert_mask&&m.maps[2].is_some(){1.-mask}else{mask};
                let mask=smooth(a.mask_range[0],a.mask_range[1],mask);
                let cap=self.paint.sample(m.maps[1],Vec2::new(0.5+0.5*n.x,0.5-0.5*n.y),Vec4::ZERO).truncate()*Vec3::from_array(a.tint);
                if cap.max_element()>=a.bright_cutoff{rgb+=cap*a.intensity*mask*Vec3::ONE.lerp(base,a.base_mix);}
            }
        }
        if m.unlit{rgb=base;}else{rgb+=Vec3::from_array([m.emissive[0],m.emissive[1],m.emissive[2]])+base*m.emissive[3];}
        let rgb=(rgb.clamp(Vec3::ZERO,Vec3::ONE)*alpha*255.).round();
        [rgb.z as u8,rgb.y as u8,rgb.x as u8,(alpha*255.).round() as u8]
    }
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test] fn posed_normal_selects_authored_matcap_and_alpha_is_premultiplied(){
    use super::super::{Layer,Toon};
    let mut mat=Material::default();mat.alpha=0.5;mat.mode=2;mat.double=true;
    mat.maps[1]=Some(MapRef{image:1,sampler:9});
    mat.toon=Some(Toon{additive_matcap:Layer{intensity:1.,..Default::default()},..Default::default()});
    let mut image=image::RgbaImage::new(2,1);image.put_pixel(0,0,image::Rgba([255,0,180,255]));image.put_pixel(1,0,image::Rgba([28,190,255,255]));
    let a=Arc::new(Assets::new(vec![mat],[(1,image)].into(),None));let p=PropPaint::prepare(&a,&[0]);
    let face=Face{part:0,ids:[0,1,2],blend:None,normals:[Vec3::Z;3],double_sided:true,skin:false};
    let shade=|x:f32| p.face(face,[Vec3::ZERO,Vec3::X,Vec3::Y],[Vec3::new(x,0.,0.6);3],[Vec2::ZERO;3]).unwrap().bgra(0.3,0.3,[0,0,0,255]);
    assert_eq!(shade(-0.8),[90,0,128,128]);assert_eq!(shade(0.8),[128,95,14,128]);
 }
}
