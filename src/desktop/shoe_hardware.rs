//! Conservative ownership of separate hardware islands in a mixed material.
//! Runs once on the rest pose. No name alone can transfer a triangle.
use super::{Rig, Role};
use super::super::wardrobe_interaction::Kind;
use glam::{IVec3,Mat4,Vec3};
use std::collections::{HashMap, HashSet};
const NONE:u8=255;
const CELL:f32=0.0075; // physical metres after removing the avatar normalization
type Grid=HashMap<IVec3,Vec<(Vec3,Vec3)>>;

pub(super) fn allowed_material(label:Option<&str>, base:[f32;4], textured:bool)->bool {
    let name=label.unwrap_or("").to_lowercase();
    let forbidden=["skin","body","sock","stocking","nylon","tights","cloth","fabric","legwear",
        "lacewear","hair","heel_skin","face","dress","skirt","garment","leather","legging","sleeve",
        "skinmesh","身体","肌","皮肤","皮膚","袜","襪","布","髪","髮","头发","頭髮","衣","裙","кож","чул","ткан"];
    if forbidden.iter().any(|s|name.contains(s)) {return false;}
    let labelled=["metal","rivet","stud","hardware","buckle","eyelet","button","clasp","spike","ornament","金属","金屬","铆钉","鋲","заклеп","заклёп","пряжк"]
        .iter().any(|s|name.contains(s));
    let lo=base[0].min(base[1]).min(base[2]); let hi=base[0].max(base[1]).max(base[2]);
    // Plain achromatic, opaque hardware is often authored on a shared solid material.
    // Textured materials require explicit hardware semantics. Never infer from colour alone.
    base[3]>=0.999 && (labelled || (!textured && hi-lo<=0.035))
}
fn root(par:&mut [usize],mut n:usize)->usize{
    while par[n]!=n{par[n]=par[par[n]];n=par[n];}n
}
fn insert_seed(grid:&mut Grid,pos:Vec3,n:Vec3) {
    if pos.is_finite() && n.length_squared()>0.0{
        grid.entry((pos/CELL).floor().as_ivec3()).or_default().push((pos,n));
    }
}
fn near(grid:&Grid,p:Vec3)->Option<(f32,f32)>{
    let cell=(p/CELL).floor().as_ivec3();
    let mut best=CELL*CELL;let mut signed=None;
    for z in -1..=1{for y in -1..=1{for x in -1..=1{
        if let Some(bucket)=grid.get(&(cell+IVec3::new(x,y,z))){
            // An extremely dense/degenerate source cannot safely establish unique attachment.
            if bucket.len()>512{return None;}
            for &(q,n) in bucket{
                let d=p-q;let dist=d.length_squared();
                if dist<best{best=dist;signed=Some(d.dot(n));}
            }
        }
    }}}
    signed.map(|h|(best.sqrt(),h))
}
struct Island{side:usize,center:Vec3,n:usize,extent:f32,faces:Vec<usize>}
fn select(points:&[Vec3],indices:&[u32],weights:&[[f32;2]],feet:[Vec3;2],shell:&[Grid;2])->(Vec<u8>,usize){
    let axis=(feet[1]-feet[0]).normalize_or_zero();
    if axis.length_squared()<0.5 || points.len()!=weights.len(){return (vec![],0);}
    let mut par:Vec<_>=(0..points.len()).collect();
    for t in indices.chunks_exact(3){
        if t.iter().any(|&v|v as usize>=points.len()){return (vec![],0);}
        let a=root(&mut par,t[0] as usize);let b=root(&mut par,t[1] as usize);let c=root(&mut par,t[2] as usize);
        par[b]=a;par[c]=a;
    }
    let mut parts:HashMap<usize,Vec<usize>>=HashMap::new();
    for (i,t) in indices.chunks_exact(3).enumerate(){parts.entry(root(&mut par,t[0] as usize)).or_default().push(i);}
    let mut islands=vec![];
    for faces in parts.into_values(){
        if !(4..=1024).contains(&faces.len()){continue;}
        let ids=faces.iter().flat_map(|&f|indices[3*f..3*f+3].iter().map(|&v|v as usize)).collect::<HashSet<_>>();
        let mut sum=Vec3::ZERO;let mut lo=Vec3::splat(f32::INFINITY);let mut hi=-lo;
        for &v in &ids{let p=points[v];sum+=p;lo=lo.min(p);hi=hi.max(p);}
        let center=sum/(ids.len() as f32);let extent=(hi-lo).max_element();
        if !center.is_finite() || !(0.001..=0.045).contains(&extent){continue;}
        let side=usize::from(center.distance_squared(feet[1])<center.distance_squared(feet[0]));
        if ids.iter().any(|&v|weights[v][side]<0.88 || weights[v][1-side]>0.03){continue;}
        let mut contact=f32::INFINITY; let mut outside=0usize; let mut crest=0.0f32;
        let attached=ids.iter().all(|&v|{
            let p=points[v];
            let Some((dist,h))=near(&shell[side],p)else{return false;};
            if near(&shell[1-side],p).is_some(){return false;}
            contact=contact.min(dist);outside+=usize::from(h>0.0002);crest=crest.max(h);true
        });
        if !attached || contact>0.002 || outside*3<ids.len() || crest<0.0008{continue;}
        islands.push(Island{side,center,n:ids.len(),extent,faces});
    }
    if islands.len()>1024{return (vec![],0);}
    // In a single-view importer an isolated anklet next to the shoe is ambiguous.
    // Only matched bilateral components with the same topology and attachment geometry.
    let mut retained=0usize;let mut out=vec![NONE;indices.len()/3];
    for a in &islands{
        let d=a.center-feet[a.side];let reflected=feet[1-a.side]+d-2.*d.dot(axis)*axis;
        let mut partners=islands.iter().filter(|b|b.side!=a.side && a.n==b.n && a.faces.len()==b.faces.len()
            && (a.extent-b.extent).abs()<=0.002 && reflected.distance(b.center)<=0.005);
        let Some(b)=partners.next()else{continue;};if partners.next().is_some(){continue;}
        let db=b.center-feet[b.side];let back=feet[a.side]+db-2.*db.dot(axis)*axis;
        if islands.iter().filter(|c|c.side==a.side && c.n==b.n && c.faces.len()==b.faces.len()
            &&(c.extent-b.extent).abs()<=0.002 && back.distance(c.center)<=0.005).count()!=1{continue;}
        for &f in &a.faces{out[f]=a.side as u8;}retained+=1;
    }
    if retained==0{out.clear();} (out,retained)
}

pub(super) fn bind(rig:&Rig,world:&[Mat4],palettes:&[Vec<Mat4>],feet:[Vec3;2],slots:&[Option<Kind>],sides:&mut [Vec<u8>],skin_hint:&[bool]){
    if !rig.scale.is_finite() || rig.scale<=0.0{return;}
    let mut seeds=Vec::new();
    for (i,p) in rig.parts.iter().enumerate(){
        if slots[i]!=Some(Kind::Footwear) || p.skin.is_none(){continue;}
        if !rig.parts.iter().enumerate().any(|(j,q)|slots[j].is_none() && q.hardware_candidate && q.node==p.node && q.skin==p.skin){continue;}
        let pp=rig.posed_part(p,&rig.weights,palettes,world).0;
        let mut normals=vec![Vec3::ZERO;pp.len()]; let mut owners=vec![NONE;pp.len()];
        for (f,t) in p.indices.chunks_exact(3).enumerate(){let [a,b,c]=[t[0] as usize,t[1] as usize,t[2] as usize];
            let n=(pp[b]-pp[a]).cross(pp[c]-pp[a]);for v in [a,b,c]{normals[v]+=n;owners[v]=sides[i][f];}
        }
        let mut g=[Grid::new(),Grid::new()];
        for (v,&s) in owners.iter().enumerate(){if s<2{insert_seed(&mut g[s as usize],pp[v]/rig.scale,normals[v].normalize_or_zero());}}
        seeds.push((i,g));
    }
    if seeds.is_empty(){return;}
    let feet=feet.map(|v|v/rig.scale);
    for (i,p) in rig.parts.iter().enumerate(){
        if !p.hardware_candidate || p.tags.role!=Role::Plain || slots[i].is_some() || p.synthetic_inner || p.nylon.is_some()
            || p.skin_material_rank>0 || !p.opaque_backing || skin_hint.get(i).copied().unwrap_or(false){continue;}
        let mut parents=seeds.iter().filter(|(j,_)|{let a=&rig.parts[*j];p.node==a.node && p.skin==a.skin
            && p.tags.outfits==a.tags.outfits && p.tags.hairstyles==a.tags.hairstyles});
        let Some((_,shell))=parents.next()else{continue;};if parents.next().is_some(){continue;}
        let Some(sk)=p.skin.and_then(|s|rig.skins.get(s))else{continue;};
        let lower=[rig.bones.get("leftLowerLeg"),rig.bones.get("rightLowerLeg")];
        if lower.iter().any(|b|b.is_none()){continue;}
        let owners=sk.joints.iter().map(|&j|{let mut n=Some(j);while let Some(k)=n{
            if let Some(s)=lower.iter().position(|&b|b==Some(&k)){return Some(s);}
            n=rig.parents[k];}None}).collect::<Vec<_>>();
        let w=(0..p.positions.len()).map(|v|{let mut acc=[0.;2];let mut sum=0.;
            for (j,a) in p.joint_weights(v){if a>0. && a.is_finite(){sum+=a;if let Some(Some(s))=owners.get(j as usize){acc[*s]+=a;}}}
            if sum>0.{acc.map(|x|x/sum)}else{[0.;2]}}).collect::<Vec<_>>();
        let mut posed=rig.posed_part(p,&rig.weights,palettes,world).0;
        for v in &mut posed{*v/=rig.scale;}
        let (map,_)=select(&posed,&p.indices,&w,feet,shell);
        if !map.is_empty(){sides[i]=map;}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn hardware_labels_and_neutral_materials_never_override_skin_or_cloth(){
        assert!(allowed_material(Some("Buckle.02"),[0.4,0.2,0.1,1.],true));
        assert!(allowed_material(Some("Neutral"),[0.1,0.1,0.1,1.],false));
        for n in ["Stocking","bodyMetal","Cloth black","袜"]{assert!(!allowed_material(Some(n),[0.1,0.1,0.1,1.],false));}
        assert!(!allowed_material(Some("unknown"),[0.1,0.1,0.1,1.],true));
    }
    #[test] fn hardware_island_ownership_is_local_paired_outside_and_weighted(){
        let feet=[Vec3::new(-0.1,0.,0.),Vec3::new(0.1,0.,0.)];let mut g=[Grid::new(),Grid::new()];
        let mut pts=vec![]; let mut w=vec![]; let mut ids=vec![];
        for (s,&foot) in feet.iter().enumerate(){
            let v=pts.len() as u32;
            for (x,y,z) in [(0.,0.001,0.),(0.003,0.002,0.),(0.002,0.003,0.003),(0.,0.002,0.002)] {
                let x=if s==0{x}else{-x};let p=foot+Vec3::new(x,y,z);
                pts.push(p); let mut weight=[0.;2];weight[s]=1.;w.push(weight);insert_seed(&mut g[s],foot+Vec3::new(x,0.,z),Vec3::Y);
            }
            ids.extend([v,v+2,v+1,v,v+1,v+3,v+1,v+2,v+3,v+2,v,v+3]);
        }
        let valid=select(&pts,&ids,&w,feet,&g);assert_eq!(valid,(vec![0,0,0,0,1,1,1,1],2));
        let mut wrong=w.clone();wrong[1]=[0.6,0.4];assert_eq!(select(&pts,&ids,&wrong,feet,&g).1,0);
        let mut inside=pts.clone();for p in &mut inside{p.y *= -1.;}assert_eq!(select(&inside,&ids,&w,feet,&g).1,0);
        let mut far=pts.clone();far[5].z+=0.1;assert_eq!(select(&far,&ids,&w,feet,&g).1,0);
        assert_eq!(select(&pts,&ids[..12],&w,feet,&g).1,0);
        // Same destination material, unrelated distant island remains unowned.
        let mut three=pts.clone();three.extend(pts[..4].iter().map(|p|*p+Vec3::Y));let mut ww=w.clone();ww.extend_from_slice(&w[..4]);
        let mut ii=ids.clone();ii.extend(ids[..12].iter().map(|i|*i+8));let m=select(&three,&ii,&ww,feet,&g).0;
        assert_eq!(&m[8..],&[NONE;4]);
    }
    #[test] #[ignore="requires explicit local NiceMaid fixture, not distributed"]
    fn native_nicemaid_shoe_accessories_are_selected_without_taking_full_material(){
        let p=std::env::var("ANI_SHOE_HARDWARE_PROBE").unwrap();
        let rig=Rig::open_for_window(std::path::Path::new(&p),true).unwrap();
        let mut hardware=[0;2];let mut primary=[0;2];let mut leftover=0;
        for (i,p) in rig.parts.iter().enumerate(){if !rig.wear.has_shoe_part(i){continue;}
            for f in 0..p.indices.len()/3{match rig.wear.shoe_side(i,f){Some(s)=>if rig.wear.kind(i)==Some(Kind::Footwear){primary[s]+=1;}else{hardware[s]+=1;},None=>leftover+=1}}
        }
        println!("owned primary={primary:?} hardware={hardware:?}, retained mixed-material triangles={leftover}");
        assert_eq!(primary,[8015,8015]);assert_eq!(hardware,[8544,8544]);assert_eq!(leftover,16496);
    }
}
