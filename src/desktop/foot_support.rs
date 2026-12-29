//! Conservative second path for footwear over an unnamed or merged underlayer.
//! Evaluate one independently visible primitive and one foot at a time, at bind only.
use glam::{IVec3, Vec3};
use std::collections::{HashMap, HashSet};

pub(super) fn closed_top(
    points: &[Vec3], indices: &[u32], foot: Vec3, toe: Vec3, scale: f32,
    owned: impl Fn(usize) -> bool, mut visible: impl FnMut([usize; 3]) -> bool,
) -> Option<f32> {
    let line = (toe - foot) * Vec3::new(1., 0., 1.);
    let len = line.length();
    if !scale.is_finite() || !(0.035..=0.32).contains(&(len / scale)) { return None; }
    let forward = line / len;
    let across = forward.cross(Vec3::Y);
    let mut edges = HashMap::<(IVec3, IVec3), usize>::new();
    let mut links = HashMap::<IVec3, Vec<IVec3>>::new();
    let mut positions = HashMap::new();
    for tri in indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if !ids.iter().all(|&v| v < points.len() && owned(v)) { continue; }
        let xyz = ids.map(|v| (points[v] - foot) / scale);
        if xyz.iter().any(|q| !q.is_finite() || q.y > 0.65 || q.y < -0.32
            || q.dot(across).abs() > 0.22 || q.dot(forward).abs() > 0.45) || !visible(ids) { continue; }
        // Weld coincident seams before testing edge incidence.
        let keys = xyz.map(|q| (q * 10000.).round().as_ivec3());
        if keys[0]==keys[1] || keys[0]==keys[2] || keys[1]==keys[2] { continue; }
        for i in 0..3 {
            let (a,b) = (keys[i],keys[(i+1)%3]);
            positions.insert(a,xyz[i]);
            links.entry(a).or_default().push(b);
            links.entry(b).or_default().push(a);
            let edge = if a.to_array() < b.to_array() {(a,b)} else {(b,a)};
            *edges.entry(edge).or_default() += 1;
        }
    }
    let mut seen = HashSet::new();
    let mut best: Option<f32> = None;
    for &seed in links.keys() {
        if !seen.insert(seed) { continue; }
        let mut stack = vec![seed];
        let mut closed = true;
        let mut sole = 0;
        let mut sections = [(f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY); 3];
        let mut top = f32::NEG_INFINITY;
        while let Some(a) = stack.pop() {
            let q = positions[&a];
            top = top.max(q.y);
            let t = q.dot(forward) * scale / len;
            let x = q.dot(across);
            if q.y < -0.015 && x.abs() < 0.15 && (-0.6..=1.8).contains(&t) {
                sole += 1;
                let k = if t < 0.25 {0} else if t < 0.8 {1} else {2};
                let (l,r,lo,hi) = &mut sections[k];
                *l = l.min(x); *r = r.max(x); *lo = lo.min(q.y); *hi = hi.max(q.y);
            }
            for &b in &links[&a] {
                if seen.insert(b) { stack.push(b); }
                if q.y < 0.01 {
                    let edge = if a.to_array() < b.to_array() {(a,b)} else {(b,a)};
                    if edges[&edge] != 2 { closed = false; }
                }
            }
        }
        if closed && top > 0.01 && sole >= 12 &&
            sections.iter().all(|&(l,r,lo,hi)| l < -0.005 && r > 0.005 && hi-lo > 0.005) {
            best = Some(best.unwrap_or(f32::NEG_INFINITY).max(foot.y + top * scale));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_open_flat_unweighted_and_disconnected_foot_surfaces() {
        let mut points = Vec::new();
        let mut indices = Vec::new();
        // Closed tube from heel to toes with independent width and thickness.
        for (i,z) in [-0.02,0.04,0.1,0.14].into_iter().enumerate() {
            for (x,y) in [(-0.03,-0.06),(0.03,-0.06),(0.03,-0.03),(-0.03,-0.03)] {
                points.push(Vec3::new(x,y,z));
            }
            if i>0 {
                for j in 0..4 {
                    let a=(i as u32-1)*4+j;
                    let b=(i as u32-1)*4+(j+1)%4;
                    indices.extend([a,b,a+4,b,b+4,a+4]);
                }
            }
        }
        points.push(Vec3::new(0.,0.07,0.));
        indices.extend([0,1,16,1,2,16,2,3,16,3,0,16,12,13,14,12,14,15]);
        let probe=|p:&[Vec3],i:&[u32],owned:bool,opaque:bool| closed_top(p,i,Vec3::ZERO,Vec3::Z*0.12,1.,|_|owned,|_|opaque);
        assert!(probe(&points,&indices,true,true).is_some());
        assert!(probe(&points,&indices[3..],true,true).is_none());
        assert!(probe(&points,&indices,false,true).is_none());
        assert!(probe(&points,&indices,true,false).is_none());
        let mut gap=indices.clone();gap.drain(24..48);
        assert!(probe(&points,&gap,true,true).is_none());
        for v in &mut points {v.y=-0.04;}
        assert!(probe(&points,&indices,true,true).is_none());
    }
}

// Conservative raster of the verified foot UVs. Fill only a small masked area
// from visible neighbours on that same island. Never create missing geometry.
pub(super) fn patch(
    dims:[usize;2], alpha:&[u8], threshold:f32, tris:&[[eframe::egui::Pos2;3]]
) -> Option<Vec<(usize,usize)>> {
    use std::collections::VecDeque;
    let [w,h]=dims;
    if w*h!=alpha.len() || tris.is_empty() || threshold>255. {return None;}
    let mut flags=vec![0u8;w*h];
    let mut pixels=Vec::new();
    let mut budget=12_000_000usize;
    for tri in tris {
        if tri.iter().any(|p| !(0. ..=1.).contains(&p.x) || !(0. ..=1.).contains(&p.y)) {return None;}
        let [a,b,c]=tri.map(|p|glam::Vec2::new(p.x*w as f32,p.y*h as f32));
        let lo=a.min(b).min(c).floor().as_uvec2();
        let hi=a.max(b).max(c).ceil().as_uvec2();
        budget=budget.checked_sub(((hi.x-lo.x)*(hi.y-lo.y)) as usize)?;
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                let p=glam::Vec2::new(x as f32+0.5,y as f32+0.5);
                let d=[(b-a).perp_dot(p-a),(c-b).perp_dot(p-b),(a-c).perp_dot(p-c)];
                if d.iter().any(|&v|v>0.) && d.iter().any(|&v|v<0.) {continue;}
                let i=y as usize*w+x as usize;
                if flags[i]==0 {
                    flags[i]=if alpha[i] as f32>=threshold {2} else {1};
                    pixels.push(i);
                }
            }
        }
    }
    let missing=pixels.iter().filter(|&&i| flags[i]==1).count();
    if pixels.len()<16 || missing*5>pixels.len() || missing>250_000 {return None;}
    // A cutout often has a baked outline extending into the opaque pixels.
    // Reach past it on the same foot island before propagating colour.
    let neighbours=|i:usize| [i.wrapping_sub(w),i+w,if i%w>0{i-1}else{i},if i%w+1<w{i+1}else{i}];
    let mut missing=missing;
    if missing>=128 {
        let mut frontier:Vec<_>=pixels.iter().copied().filter(|&i|flags[i]==1).collect();
        let limit=(w.min(h)/160).min(16);
        for _ in 0..limit {
            let mut next=Vec::new();
            for i in frontier {
                for j in neighbours(i){
                    if flags.get(j)==Some(&2){flags[j]=1;next.push(j);}
                }
            }
            missing+=next.len();
            if missing>250_000 || missing*3>pixels.len(){return None;}
            frontier=next;
        }
    }
    // Give filtered samples a small gutter where the repaired UV island
    // meets transparent atlas space. Never overwrite another visible island.
    if missing>=128 {
        let mut frontier:Vec<_>=pixels.iter().copied().filter(|&i| flags[i]==1).collect();
        for _ in 0..3 {
            let mut next=Vec::new();
            for i in frontier {
                for j in neighbours(i){
                    if flags.get(j)==Some(&0) && (alpha[j] as f32)<threshold {
                        flags[j]=1;
                        next.push(j);
                    }
                }
            }
            missing+=next.len();
            if missing>250_000{return None;}
            frontier=next;
        }
    }
    let mut patch=Vec::with_capacity(missing);
    let mut q=VecDeque::new();
    for &i in &pixels {
        if flags[i]==2 && neighbours(i).iter().any(|&j|flags.get(j)==Some(&1)) { q.push_back((i,i)); }
    }
    while let Some((i,source))=q.pop_front() {
        for j in neighbours(i) {
            if flags.get(j)==Some(&1) {
                flags[j]=2;patch.push((j,source));q.push_back((j,source));
            }
        }
    }
    (patch.len()==missing).then_some(patch)
}

#[test]
fn masked_foot_repair_is_local_and_bounded() {
    use eframe::egui::pos2;
    let [a,b,c,d]=[pos2(0.,0.),pos2(0.5,0.),pos2(0.5,1.),pos2(0.,1.)];
    let tris=[[a,b,c],[a,c,d]];
    let mut alpha=vec![255;256];
    alpha[51]=0;alpha[52]=0;alpha[62]=0;
    let fill=patch([16,16],&alpha,128.,&tris).unwrap();
    assert_eq!(fill.len(),2);
    assert!(fill.iter().all(|&(i,j)| (i==51 || i==52) && alpha[j]==255));
    alpha.fill(0);
    assert!(patch([16,16],&alpha,128.,&tris).is_none());
}

/// Pair opposite UV edges on the same physical ankle. Only inspect the
/// already verified foot material, never unrelated charts on the torso.
pub(super) fn ankle_edges(points:&[Vec3],indices:&[u32],uv:&[eframe::egui::Pos2],ankle:Vec3,scale:f32)
    -> Vec<[eframe::egui::Pos2;4]> {
    let mut edges=HashMap::<_,[eframe::egui::Pos2;2]>::new();
    let mut pairs=Vec::new();
    for tri in indices.chunks_exact(3){
        for j in 0..3 {
            let (a,b)=(tri[j] as usize,tri[(j+1)%3] as usize);
            if a>=uv.len() || b>=uv.len(){continue;}
            let delta=|i:usize|(points[i]-ankle)/scale;
            if [a,b].iter().any(|&i|delta(i).length()>0.125){continue;}
            let key=|i|(delta(i)*100000.).round().as_ivec3().to_array();
            let (a,b)=if key(a)<key(b){(a,b)}else{(b,a)};
            if let Some([c,d])=edges.remove(&(key(a),key(b))){
                if uv[a].distance(c)>0.01 && uv[b].distance(d)>0.01 {
                    pairs.push([uv[a],uv[b],c,d]);
                }
            }else{edges.insert((key(a),key(b)),[uv[a],uv[b]]);}
        }
    }
    pairs
}

#[test]
fn repair_avoids_the_baked_rim_and_stays_local(){
    use eframe::egui::pos2;
    let [a,b,c,d]=[pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)];
    let mut alpha=vec![255;256*256];
    for y in 120..136{for x in 120..136{alpha[y*256+x]=0;}}
    let fill=patch([256,256],&alpha,128.,&[[a,b,c],[a,c,d]]).unwrap();
    assert!(fill.iter().all(|&(i,j)| alpha[j]==255 &&
        (119..137).contains(&(i%256)) && (119..137).contains(&(i/256))));
    assert_eq!(fill.iter().filter(|&&(i,_)|alpha[i]==0).count(),256);
    assert!(fill.iter().any(|&(i,_)|alpha[i]==255));
}
