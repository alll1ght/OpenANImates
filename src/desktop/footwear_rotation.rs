// Inverse-map the actual premultiplied BGRA source, never its previous frame.
// Both sampler and collision hull rotate about the same logical canvas centre.
pub(super) fn turn_bgra(size:[usize;2], original:&[u8], dst:&mut [u8], angle:f32){
    let [w,h]=size; debug_assert_eq!(original.len(),w*h*4);debug_assert_eq!(dst.len(),original.len());
    if angle.abs()<1e-5{dst.copy_from_slice(original);return;}
    let (sn,cs)=angle.sin_cos();let cx=w as f32*0.5;let cy=h as f32*0.5;
    for (y,row) in dst.chunks_exact_mut(w*4).enumerate(){
        let ry=y as f32+0.5-cy;let mut sx=cs*(0.5-cx)+sn*ry+cx-0.5;let mut sy=-sn*(0.5-cx)+cs*ry+cy-0.5;
        for pixel in row.chunks_exact_mut(4){
            if sx<=-1.||sx>=w as f32||sy<=-1.||sy>=h as f32{pixel.fill(0);}
            else{
                let ix=sx.floor() as isize;let iy=sy.floor() as isize;
                let fx=sx-ix as f32;let fy=sy-iy as f32;
                let mut out=[0f32;4];
                for (ox,oy,m) in [(0,0,(1.-fx)*(1.-fy)),(1,0,fx*(1.-fy)),(0,1,(1.-fx)*fy),(1,1,fx*fy)]{
                    let x=ix+ox;let y=iy+oy;
                    if x>=0&&y>=0&&(x as usize)<w&&(y as usize)<h{
                        let p=(y as usize*w+x as usize)*4;
                        for c in 0..4{out[c]+=original[p+c] as f32*m;}
                    }
                }
                for c in 0..4{pixel[c]=out[c].round() as u8;}
            }
            sx+=cs;sy-=sn;
        }
    }
}
#[cfg(test)] mod tests{
    #[test]fn rotated_rgba_is_transparent_uses_source_and_preserves_premultiplication(){
        let mut src=vec![0;9*9*4];src[(4*9+6)*4..(4*9+6)*4+4].copy_from_slice(&[50,80,40,120]);
        let mut dst=vec![0;src.len()];super::turn_bgra([9,9],&src,&mut dst,std::f32::consts::FRAC_PI_2);
        assert_eq!(&dst[(6*9+4)*4..(6*9+4)*4+4],&[50,80,40,120]);assert_eq!(&dst[(4*9+6)*4..(4*9+6)*4+4],&[0;4]);
        for a in [0.1,1.3,1.9,3.8]{super::turn_bgra([9,9],&src,&mut dst,a);assert!(dst.chunks_exact(4).all(|p| p[0]<=p[3]&&p[1]<=p[3]&&p[2]<=p[3]));}
    }
}
