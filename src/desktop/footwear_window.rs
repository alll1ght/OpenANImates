//! Dedicated Win32 per-pixel-alpha prop window, independent of the avatar compositor.
use std::{ptr::{null,null_mut},sync::{OnceLock,Mutex}};
use windows_sys::Win32::{
    Foundation::{HWND,POINT,SIZE,LPARAM,WPARAM,LRESULT,HINSTANCE},
    Graphics::Gdi::{ClientToScreen,CreateCompatibleDC,CreateDIBSection,SelectObject,DeleteObject,DeleteDC,
        BITMAPINFO,BITMAPINFOHEADER,DIB_RGB_COLORS,BI_RGB,HDC,HBITMAP,HGDIOBJ,BLENDFUNCTION,AC_SRC_OVER,AC_SRC_ALPHA},
    UI::{WindowsAndMessaging::*,Input::KeyboardAndMouse::{SetCapture,GetCapture,ReleaseCapture}},
};
#[link(name="kernel32")]
extern "system" { fn GetModuleHandleW(name:*const u16)->HINSTANCE; }
#[derive(Clone,Copy,Debug)] pub(super) enum Input { Down([i32;2]), Move([i32;2]), Up([i32;2]), Cancel, Close }
struct Mail { events:Mutex<Vec<(Input,std::time::Instant)>>, ctx:eframe::egui::Context }
impl Mail {
    fn push(&self,e:Input) {
        if let Ok(mut q)=self.events.lock(){
            // Preserve a short path for release velocity, including several mouse
            // messages delivered in the same repaint. Never delete press/release.
            if q.len()>=128 {if let Some(i)=q.iter().position(|(e,_)|matches!(e,Input::Move(_))){q.remove(i);}}
            #[link(name="kernel32")]
            extern "system" { fn GetTickCount()->u32; }
            let now=std::time::Instant::now();
            let age=unsafe{GetTickCount().wrapping_sub(GetMessageTime() as u32)}.min(250);
            let ts=now.checked_sub(std::time::Duration::from_millis(age as u64)).unwrap_or(now);
            q.push((e,ts));
        }
        self.ctx.request_repaint();
    }
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
    let mail=(GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Mail).as_ref();
    let point=||{
        let mut p=POINT{x:l as i16 as i32,y:(l>>16) as i16 as i32};
        (ClientToScreen(hwnd,&mut p)!=0).then_some([p.x,p.y])
    };
    match msg {
        WM_MOUSEACTIVATE=>MA_NOACTIVATE as LRESULT,
        WM_LBUTTONDOWN=>{if let (Some(m),Some(p))=(mail,point()){SetCapture(hwnd);m.push(Input::Down(p));} 0}
        WM_MOUSEMOVE if GetCapture()==hwnd=>{if let (Some(m),Some(p))=(mail,point()){m.push(Input::Move(p));} 0}
        WM_LBUTTONUP=>{if let (Some(m),Some(p))=(mail,point()){m.push(Input::Up(p));} if GetCapture()==hwnd{ReleaseCapture();} 0}
        WM_CAPTURECHANGED|WM_CANCELMODE=>{if let Some(m)=mail{m.push(Input::Cancel);} 0}
        WM_CLOSE=>{if let Some(m)=mail{m.push(Input::Close);} 0}
        _=>DefWindowProcW(hwnd,msg,w,l)
    }
}
const CLASS:&[u16]=&[65,78,73,95,70,111,111,116,119,101,97,114,95,65,108,112,104,97,0];
pub(super) struct Layered{
    hwnd:HWND,dc:HDC,bitmap:HBITMAP,previous:HGDIOBJ,mail:Box<Mail>,
    size:SIZE,last:Option<[i32;2]>,bits:*mut u8,last_angle:f32,
}
impl Layered{
    pub fn new(size:[usize;2],pixels:&[u8],point:[i32;2],ctx:&eframe::egui::Context)->Option<Self>{
        let [w,h]=size;
        if w==0||h==0||pixels.len()!=w*h*4{return None;}
        unsafe{
            static REGISTERED:OnceLock<bool>=OnceLock::new();
            let inst=GetModuleHandleW(null());
            if !*REGISTERED.get_or_init(||{
                let c=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:inst,lpszClassName:CLASS.as_ptr(),..Default::default()};
                RegisterClassW(&c)!=0
            }){return None;}
            let title:Vec<u16>="ANI footwear".encode_utf16().chain(Some(0)).collect();
            let hwnd=CreateWindowExW(WS_EX_LAYERED|WS_EX_TOOLWINDOW|WS_EX_TOPMOST|WS_EX_NOACTIVATE,
                CLASS.as_ptr(),title.as_ptr(),WS_POPUP,point[0],point[1],w as i32,h as i32,null_mut(),null_mut(),inst,null());
            if hwnd.is_null(){return None;}
            let mail=Box::new(Mail{events:Mutex::new(Vec::new()),ctx:ctx.clone()});
            SetWindowLongPtrW(hwnd,GWLP_USERDATA,(&*mail as *const Mail) as isize);
            let dc=CreateCompatibleDC(null_mut());
            if dc.is_null(){DestroyWindow(hwnd);return None;}
            let info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{
                biSize:std::mem::size_of::<BITMAPINFOHEADER>() as u32,biWidth:w as i32,biHeight:-(h as i32),
                biPlanes:1,biBitCount:32,biCompression:BI_RGB,..Default::default()
            },..Default::default()};
            let mut bits=null_mut();
            let bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
            if bitmap.is_null()||bits.is_null(){
                if !bitmap.is_null(){DeleteObject(bitmap);}
                DeleteDC(dc);DestroyWindow(hwnd);return None;
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(),bits.cast::<u8>(),pixels.len());
            let previous=SelectObject(dc,bitmap);
            if previous.is_null(){DeleteObject(bitmap);DeleteDC(dc);DestroyWindow(hwnd);return None;}
            let mut out=Self{hwnd,dc,bitmap,previous,mail,size:SIZE{cx:w as i32,cy:h as i32},last:None,bits:bits.cast(),last_angle:0.};
            if !out.move_to(point){return None;}
            ShowWindow(hwnd,SW_SHOWNOACTIVATE);
            Some(out)
        }
    }
    /// Called only after an eligible mouse press on the avatar. Transfer its
    /// ongoing capture to this alpha window, without generating a second click.
    pub fn inherit_press(&self){unsafe{SetCapture(self.hwnd);}}
    pub fn release_capture(&self){unsafe{if GetCapture()==self.hwnd{ReleaseCapture();}}}
    pub fn move_to(&mut self,point:[i32;2])->bool{
        if self.last==Some(point){return true;}
        let dst=POINT{x:point[0],y:point[1]};
        let src=POINT{x:0,y:0};
        let alpha=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        let ok=unsafe{UpdateLayeredWindow(self.hwnd,null_mut(),&dst,&self.size,self.dc,&src,0,&alpha,ULW_ALPHA)!=0};
        if ok{self.last=Some(point);}
        ok
    }
    // Keep the SAME native window. Only grow the DIB when projected live
    // geometry exceeds the capture bitmap (e.g. zooming or switching monitor).
    pub fn present_frame(&mut self,pt:[i32;2],size:[usize;2],rgba:&[u8])->bool{
        let [w,h]=size;
        if w==0||h==0||w>1024||h>1024||rgba.len()!=w*h*4{return false;}
        unsafe{
            if w as i32!=self.size.cx || h as i32!=self.size.cy{
                let info=BITMAPINFO{bmiHeader:BITMAPINFOHEADER{
                    biSize:std::mem::size_of::<BITMAPINFOHEADER>() as u32,biWidth:w as i32,biHeight:-(h as i32),biPlanes:1,
                    biBitCount:32,biCompression:BI_RGB,..Default::default()},..Default::default()};
                let mut bits=null_mut();
                let bmp=CreateDIBSection(self.dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
                if bmp.is_null() || bits.is_null(){if !bmp.is_null(){DeleteObject(bmp);}return false;}
                let old=SelectObject(self.dc,bmp);
                if old.is_null() || old as isize == -1 {DeleteObject(bmp);return false;}
                DeleteObject(self.bitmap);self.bitmap=bmp;self.bits=bits.cast();self.size=SIZE{cx:w as i32,cy:h as i32};
            }
            std::ptr::copy_nonoverlapping(rgba.as_ptr(),self.bits,rgba.len());
        }
        self.last=None;self.last_angle=0.;self.move_to(pt)
    }
    pub fn present(&mut self,pt:[i32;2],angle:f32,source:&[u8])->bool{
        if (angle-self.last_angle).abs()>0.0007{
            let size=[self.size.cx as usize,self.size.cy as usize];
            if source.len()!=size[0]*size[1]*4{return false;}
            let dst=unsafe{std::slice::from_raw_parts_mut(self.bits,source.len())};
            super::shoe_rotation::turn_bgra(size,source,dst,angle);
            self.last_angle=angle;self.last=None;
        }
        self.move_to(pt)
    }
    pub fn timed_input(&self)->Vec<(Input,std::time::Instant)>{self.mail.events.lock().map(|mut q|std::mem::take(&mut *q)).unwrap_or_default()}
    #[cfg(test)] pub fn input(&self)->Vec<Input>{self.timed_input().into_iter().map(|(e,_)|e).collect()}
}
impl Drop for Layered{
    fn drop(&mut self){unsafe{
        SetWindowLongPtrW(self.hwnd,GWLP_USERDATA,0);
        DestroyWindow(self.hwnd);
        SelectObject(self.dc,self.previous);DeleteObject(self.bitmap);DeleteDC(self.dc);
    }}
}

#[cfg(test)]
mod private_desktop_tests{
    use super::*;
    use std::{ffi::c_void,ptr::null_mut,thread};
    #[link(name="user32")]
    extern "system"{
        fn CreateDesktopW(name:*const u16,device:*const u16,mode:*const c_void,flags:u32,access:u32,attr:*const c_void)->*mut c_void;
        fn SetThreadDesktop(h:*mut c_void)->i32;
        fn GetThreadDesktop(thread_id:u32)->*mut c_void;
        fn CloseDesktop(h:*mut c_void)->i32;
    }
    #[link(name="kernel32")]
    extern "system"{fn GetCurrentThreadId()->u32;}
    // No SwitchDesktop, SendInput, SetCursorPos, or windows on the user's visible desktop.
    // Send synthetic messages to two real native HWNDs only after private desktop selection.
    #[test]
    #[ignore="explicit Win32 isolated desktop test; does not require user cursor"]
    fn native_carry_handoff_probe(){
        thread::spawn(||unsafe{
            let original=GetThreadDesktop(GetCurrentThreadId());
            let name:Vec<u16>=format!("ANI_R7_QA_{}_{}",std::process::id(),GetCurrentThreadId()).encode_utf16().chain(Some(0)).collect();
            let private=CreateDesktopW(name.as_ptr(),std::ptr::null(),std::ptr::null(),0,0x000f01ff,std::ptr::null());
            if private==null_mut(){return Err(format!("CreateDesktop: {}",std::io::Error::last_os_error()));}
            if SetThreadDesktop(private)==0{
                let e=std::io::Error::last_os_error();CloseDesktop(private);return Err(format!("SetThreadDesktop: {e}"));
            }
            if GetThreadDesktop(GetCurrentThreadId())!=private{
                SetThreadDesktop(original);CloseDesktop(private);return Err("private desktop identity mismatch".to_owned());
            }
            let run=(||->Result<(),String>{
                let ctx=eframe::egui::Context::default();
                let mut bitmap=[0u8;32*32*4];
                bitmap[(15*32+24)*4..(15*32+24)*4+4].copy_from_slice(&[50,80,40,120]);
                let src=Layered::new([32,32],&bitmap,[130,210],&ctx).ok_or("source HWND")?;
                let mut dst=Layered::new([32,32],&bitmap,[140,220],&ctx).ok_or("prop HWND")?;
                SetCapture(src.hwnd);
                if GetCapture()!=src.hwnd{return Err("source capture not granted".into());}
                dst.inherit_press();
                if GetCapture()!=dst.hwnd{return Err("capture handoff not granted".into());}
                if !src.input().iter().any(|e|matches!(e,Input::Cancel)){return Err("source did not release capture".into());}
                let pack=|x:i16,y:i16| ((x as u16 as u32)|((y as u16 as u32)<<16)) as LPARAM;
                SendMessageW(dst.hwnd,WM_MOUSEMOVE,1,pack(5,6));
                if !matches!(dst.input().as_slice(),[Input::Move([145,226])]){return Err("wrong move before first release".into());}
                if !dst.move_to([177,239]){return Err("move_to failed".into());}
                // Same screen position, different angle: must update the native DIB,
                // preserve transparent background, and rotate from immutable source.
                if !dst.present([177,239],std::f32::consts::FRAC_PI_2,&bitmap){return Err("rotate DIB failed".into());}
                let native_bits=std::slice::from_raw_parts(dst.bits,bitmap.len());
                if native_bits[(24*32+16)*4..(24*32+16)*4+4] != [50,80,40,120] ||
                   native_bits[(15*32+24)*4+3]!=0 || native_bits[3]!=0{return Err("incorrect alpha/colour after rotation".into());}

                // Animated replacement keeps the exact capture HWND and top-left in place.
                let saved=dst.hwnd;let sized=vec![40u8;40*36*4];
                if !dst.present_frame([177,239],[40,36],&sized)||dst.hwnd!=saved||GetCapture()!=saved ||
                    dst.size.cx!=40 || dst.size.cy!=36 || *dst.bits!=40{return Err("same-HWND docking frame lost pixels or capture".into());}
                SendMessageW(dst.hwnd,WM_LBUTTONUP,0,pack(-13,-25));
                let events=dst.input();
                if !matches!(events.first(),Some(Input::Up([164,214])))||events.iter().any(|e|matches!(e,Input::Down(_))){
                    return Err(format!("unexpected release packets: {events:?}"));
                }
                if !GetCapture().is_null(){return Err("capture was retained after button-up".into());}
                println!("R7 private-desktop HWND: source -> prop capture; move (145,226), release outside (164,214); no second press, global cursor untouched.");
                Ok(())
            })();
            if SetThreadDesktop(original)==0{return Err(format!("restore test thread: {}",std::io::Error::last_os_error()));}
            CloseDesktop(private);
            run
        }).join().expect("private native test thread panicked").expect("private desktop handoff");
    }
}
