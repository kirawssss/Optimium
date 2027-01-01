//! Scène du mode futur. Le compositeur de Windows fait bouger, flouter et fondre les éléments sans
//! travail de notre côté ; leurs images sont dessinées en mémoire par le même code que le mode classique.
use crate::ui::Painter;
use std::{
    cell::RefCell,
    rc::Rc,
};
use windows::{
    Foundation::*,
    Graphics::{DirectX::*, Effects::*},
    System::DispatcherQueueController,
    UI::{Color, Composition::{Desktop::DesktopWindowTarget, *}},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::CLSID_D2D1GaussianBlur,
            Direct3D::*,
            Direct3D11::*,
            Gdi::*,
        },
        System::WinRT::{Composition::*, Graphics::Direct2D::*, *},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, GUID, HSTRING, Interface, PCWSTR, Result, h, implement},
};
use windows_numerics::{Vector2, Vector3};

pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
pub fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}
pub fn rgb(c: u32, a: f32) -> Color {
    Color { A: (a * 255.0) as u8, R: (c >> 16) as u8, G: (c >> 8) as u8, B: c as u8 }
}
fn span(ms: u32) -> TimeSpan {
    TimeSpan { Duration: ms as i64 * 10_000 }
}

/// Flou gaussien décrit au compositeur.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Blur(IGraphicsEffectSource, f32);
impl IGraphicsEffect_Impl for Blur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(h!("Flou").clone())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}
impl IGraphicsEffectSource_Impl for Blur_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Blur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        // Rayon, puis qualité équilibrée, puis bords étirés plutôt qu'assombris.
        if i == 0 { PropertyValue::CreateSingle(self.1) } else { PropertyValue::CreateUInt32(1) }?.cast()
    }
    fn GetSource(&self, _: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.0.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// Image en mémoire où le dessin logiciel se fait avant d'être confié au compositeur.
struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    w: i32,
    h: i32,
}
impl Dib {
    fn new(w: i32, h: i32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(dc, bmp.into());
            Ok(Self { dc, bmp, bits: bits as _, w, h })
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp.into());
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Ease {
    /// Part vite et se pose doucement : tout ce qui répond à un geste.
    Out,
    /// Dépasse à peine sa place avant de s'y poser.
    Soft,
    InOut,
}

pub struct Stage {
    pub c: Compositor,
    pub p: Painter,
    gd: CompositionGraphicsDevice,
    ctx: ID3D11DeviceContext,
    dib: RefCell<Option<Dib>>,
    ease: [CompositionEasingFunction; 3],
    blur: RefCell<Option<CompositionEffectFactory>>,
    /// Windows est réglé sans animations.
    pub still: bool,
    _queue: DispatcherQueueController,
}

thread_local! {
    static STAGE: RefCell<Option<Option<Rc<Stage>>>> = const { RefCell::new(None) };
}

/// La scène commune à toutes les fenêtres ; rien si ce Windows ne sait pas la faire.
pub fn stage() -> Option<Rc<Stage>> {
    if let Some(s) = STAGE.with(|s| s.borrow().clone()) {
        return s;
    }
    let new = match Stage::new() {
        Ok(s) => Some(Rc::new(s)),
        Err(e) => {
            crate::mark(&format!("mode futur indisponible : {e}"));
            None
        }
    };
    STAGE.with(|s| *s.borrow_mut() = Some(new.clone()));
    new
}
pub fn close() {
    let old = STAGE.with(|s| s.borrow_mut().take());
    drop(old);
}

impl Stage {
    fn new() -> Result<Self> {
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            let c = Compositor::new()?;
            // WARP : un périphérique logiciel, bien plus léger et rapide à créer que celui de la carte.
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION,
                Some(&mut dev), None, Some(&mut ctx),
            )?;
            let (dev, ctx) = (dev.ok_or(E_FAIL)?, ctx.ok_or(E_FAIL)?);
            let gd = c.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&dev)?;
            let curve = |a, b, x, y| c.CreateCubicBezierEasingFunction(v2(a, b), v2(x, y))?.cast::<CompositionEasingFunction>();
            let mut on = BOOL(1);
            let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default());
            Ok(Self {
                p: Painter::new(true)?,
                ease: [curve(0.16, 1.0, 0.3, 1.0)?, curve(0.3, 1.28, 0.5, 1.0)?, curve(0.65, 0.0, 0.35, 1.0)?],
                gd,
                ctx,
                c,
                dib: RefCell::new(None),
                blur: RefCell::new(None),
                still: !on.as_bool(),
                _queue: queue,
            })
        }
    }

    pub fn target(&self, h: HWND) -> Result<(DesktopWindowTarget, ContainerVisual)> {
        let t = unsafe { self.c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, true)? };
        let root = self.c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        t.SetRoot(&root)?;
        Ok((t, root))
    }

    pub fn group(&self) -> Result<ContainerVisual> {
        self.c.CreateContainerVisual()
    }
    /// Rectangle d'une seule couleur.
    pub fn flat(&self, c: Color) -> Result<(SpriteVisual, CompositionColorBrush)> {
        let (v, b) = (self.c.CreateSpriteVisual()?, self.c.CreateColorBrushWithColor(c)?);
        v.SetBrush(&b)?;
        Ok((v, b))
    }
    pub fn sprite(&self) -> Result<Sprite> {
        let b = self.c.CreateSurfaceBrush()?;
        b.SetStretch(CompositionStretch::Fill)?;
        let v = self.c.CreateSpriteVisual()?;
        v.SetBrush(&b)?;
        Ok(Sprite { v, b, s: None, px: (0, 0), key: None })
    }
    /// Verre : ce qui se trouve derrière, flouté.
    pub fn glass(&self, radius: f32) -> Result<SpriteVisual> {
        let mut f = self.blur.borrow_mut();
        if f.is_none() {
            let fx: IGraphicsEffect = Blur(CompositionEffectSourceParameter::Create(h!("fond"))?.cast()?, radius).into();
            *f = Some(self.c.CreateEffectFactory(&fx)?);
        }
        let b = f.as_ref().ok_or(E_FAIL)?.CreateBrush()?;
        b.SetSourceParameter(h!("fond"), &self.c.CreateBackdropBrush()?)?;
        let v = self.c.CreateSpriteVisual()?;
        v.SetBrush(&b)?;
        Ok(v)
    }
    /// Halo : une lueur ronde qui s'éteint vers les bords.
    pub fn glow(&self, c: u32, a: f32) -> Result<(SpriteVisual, [CompositionColorGradientStop; 2])> {
        let b = self.c.CreateRadialGradientBrush()?;
        let stops = [(0.0, a), (0.45, a * 0.38), (1.0, 0.0)]
            .map(|(o, a)| self.c.CreateColorGradientStopWithOffsetAndColor(o, rgb(c, a)));
        let [s0, s1, s2] = stops;
        let (s0, s1, s2) = (s0?, s1?, s2?);
        for s in [&s0, &s1, &s2] {
            b.ColorStops()?.Append(s)?;
        }
        let v = self.c.CreateSpriteVisual()?;
        v.SetBrush(&b)?;
        Ok((v, [s0, s1]))
    }
    pub fn round(&self) -> Result<CompositionRoundedRectangleGeometry> {
        self.c.CreateRoundedRectangleGeometry()
    }
    pub fn clip(&self, v: &impl Interface, g: &CompositionRoundedRectangleGeometry) -> Result<()> {
        v.cast::<Visual>()?.SetClip(&self.c.CreateGeometricClipWithGeometry(g)?)
    }

    // ------------------------------------------------------------ mouvements

    fn time(&self, ms: u32) -> u32 {
        if self.still { 0 } else { ms }
    }
    pub fn vec3(&self, o: &impl Interface, prop: &HSTRING, to: Vector3, ms: u32, e: Ease, wait: u32) {
        let _ = (|| {
            let a = self.c.CreateVector3KeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease[e as usize])?;
            a.SetDuration(span(ms))?;
            a.SetDelayTime(span(wait))?;
            o.cast::<CompositionObject>()?.StartAnimation(prop, &a)
        })();
    }
    pub fn vec2(&self, o: &impl Interface, prop: &HSTRING, to: Vector2, ms: u32, e: Ease) {
        let _ = (|| {
            let a = self.c.CreateVector2KeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease[e as usize])?;
            a.SetDuration(span(ms.max(1)))?;
            o.cast::<CompositionObject>()?.StartAnimation(prop, &a)
        })();
    }
    pub fn scalar(&self, o: &impl Interface, prop: &HSTRING, to: f32, ms: u32, e: Ease, wait: u32) {
        let _ = (|| {
            let a = self.c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease[e as usize])?;
            a.SetDuration(span(ms.max(1)))?;
            a.SetDelayTime(span(wait))?;
            o.cast::<CompositionObject>()?.StartAnimation(prop, &a)
        })();
    }
    /// Suite d'étapes `(instant de 0 à 1, valeur)`, répétée sans fin si demandé.
    pub fn frames(&self, o: &impl Interface, prop: &HSTRING, list: &[(f32, f32)], ms: u32, e: Option<Ease>, forever: bool) {
        let _ = (|| {
            let a = self.c.CreateScalarKeyFrameAnimation()?;
            let linear = self.c.CreateLinearEasingFunction()?.cast::<CompositionEasingFunction>()?;
            for (t, v) in list {
                a.InsertKeyFrameWithEasingFunction(*t, *v, e.map_or(&linear, |e| &self.ease[e as usize]))?;
            }
            a.SetDuration(span(ms))?;
            if forever {
                a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            }
            o.cast::<CompositionObject>()?.StartAnimation(prop, &a)
        })();
    }
    /// Valeurs communes, suivies par toutes les animations liées avec `bind`.
    pub fn values(&self, names: &[&str]) -> Result<CompositionPropertySet> {
        let set = self.c.CreatePropertySet()?;
        for n in names {
            set.InsertScalar(&HSTRING::from(*n), 0.0)?;
        }
        Ok(set)
    }
    /// Lie une propriété à une formule où `t` désigne ces valeurs : le compositeur la calcule à chaque image.
    pub fn bind(&self, o: &impl Interface, prop: &HSTRING, formula: &str, t: &CompositionPropertySet) -> Result<()> {
        let a = self.c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
        a.SetReferenceParameter(h!("t"), t)?;
        o.cast::<CompositionObject>()?.StartAnimation(prop, &a)
    }
    pub fn tint(&self, o: &impl Interface, to: Color, ms: u32) {
        let _ = (|| {
            let a = self.c.CreateColorKeyFrameAnimation()?;
            a.InsertKeyFrame(1.0, to)?;
            a.SetDuration(span(ms.max(1)))?;
            o.cast::<CompositionObject>()?.StartAnimation(h!("Color"), &a)
        })();
    }
    pub fn stop(&self, o: &impl Interface, prop: &HSTRING) {
        let _ = o.cast::<CompositionObject>().and_then(|o| o.StopAnimation(prop));
    }

    pub fn place(&self, v: &impl Interface, x: f32, y: f32, ms: u32, e: Ease) {
        let Ok(v) = v.cast::<Visual>() else { return };
        if self.time(ms) == 0 {
            self.stop(&v, h!("Offset"));
            let _ = v.SetOffset(v3(x, y));
        } else {
            self.vec3(&v, h!("Offset"), v3(x, y), ms, e, 0);
        }
    }
    pub fn grow(&self, v: &impl Interface, k: f32, ms: u32, e: Ease) {
        let Ok(v) = v.cast::<Visual>() else { return };
        let to = Vector3 { X: k, Y: k, Z: 1.0 };
        if self.time(ms) == 0 {
            self.stop(&v, h!("Scale"));
            let _ = v.SetScale(to);
        } else {
            self.vec3(&v, h!("Scale"), to, ms, e, 0);
        }
    }
    pub fn fade(&self, v: &impl Interface, a: f32, ms: u32) {
        let Ok(v) = v.cast::<Visual>() else { return };
        if self.time(ms) == 0 {
            self.stop(&v, h!("Opacity"));
            let _ = v.SetOpacity(a);
        } else {
            self.scalar(&v, h!("Opacity"), a, ms, Ease::Out, 0);
        }
    }
    pub fn shape(&self, g: &CompositionRoundedRectangleGeometry, r: [f32; 4], radius: f32, ms: u32, e: Ease) {
        let radius = radius.min(r[2] / 2.0).min(r[3] / 2.0).max(0.0);
        let list = [(h!("Offset"), v2(r[0], r[1])), (h!("Size"), v2(r[2], r[3])), (h!("CornerRadius"), v2(radius, radius))];
        if self.time(ms) == 0 {
            list.iter().for_each(|p| self.stop(g, p.0));
            let _ = g.SetOffset(list[0].1);
            let _ = g.SetSize(list[1].1);
            let _ = g.SetCornerRadius(list[2].1);
        } else {
            list.into_iter().for_each(|(p, v)| self.vec2(g, p, v, ms, e));
        }
    }

    // ------------------------------------------------------------ images

    fn paint(&self, pw: i32, ph: i32, scale: f32, f: impl FnOnce(&Painter)) -> Result<()> {
        let mut d = self.dib.borrow_mut();
        if d.as_ref().is_none_or(|d| d.w < pw || d.h < ph) {
            let (w, h) = d.as_ref().map_or((512, 128), |d| (d.w, d.h));
            *d = None;
            *d = Some(Dib::new(w.max(pw), h.max(ph))?);
        }
        let d = d.as_ref().ok_or(E_FAIL)?;
        self.p.offscreen(d.dc, pw, ph, scale, f)?;
        unsafe {
            let _ = GdiFlush();
        }
        Ok(())
    }

    /// Couleur dominante d'une icône, rendue assez vive pour éclairer l'interface.
    pub fn dominant(&self, b: &windows::Win32::Graphics::Direct2D::ID2D1Bitmap) -> Option<u32> {
        self.paint(24, 24, 1.0, |p| p.image(b, crate::ui::rect(0.0, 0.0, 24.0, 24.0), 1.0)).ok()?;
        let d = self.dib.borrow();
        let d = d.as_ref()?;
        let mut sum = [0.0f32; 4];
        for y in 0..24 {
            for x in 0..24 {
                let px = unsafe { std::slice::from_raw_parts(d.bits.add((y * d.w + x) as usize * 4), 4) };
                let c = [px[2] as f32, px[1] as f32, px[0] as f32];
                let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                // Les couleurs franches comptent, le blanc, le gris et le noir presque pas.
                let weight = (max - min) / 255.0 * (max - min) / max.max(1.0);
                (0..3).for_each(|i| sum[i] += c[i] * weight);
                sum[3] += weight;
            }
        }
        if sum[3] < 4.0 {
            return None;
        }
        let c = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]];
        let k = 225.0 / c[0].max(c[1]).max(c[2]).max(1.0);
        let b = |i: usize| (c[i] * k).min(255.0) as u32;
        Some(b(0) << 16 | b(1) << 8 | b(2))
    }
    /// Rend la grande image de travail quand elle ne sert plus.
    pub fn trim(&self) {
        let big = self.dib.borrow().as_ref().is_some_and(|d| d.w * d.h > 700_000);
        if big {
            *self.dib.borrow_mut() = None;
        }
    }
}

/// Image posée dans la scène, redessinée seulement quand sa clé change.
pub struct Sprite {
    pub v: SpriteVisual,
    b: CompositionSurfaceBrush,
    s: Option<CompositionDrawingSurface>,
    px: (i32, i32),
    key: Option<String>,
}
impl Sprite {
    pub fn draw(&mut self, st: &Stage, key: String, w: f32, h: f32, scale: f32, f: impl FnOnce(&Painter)) {
        if self.key.as_ref() == Some(&key) && self.px == size(w, h, scale) {
            return;
        }
        match self.render(st, w, h, scale, f) {
            Ok(()) => self.key = Some(key),
            Err(e) => crate::mark(&format!("dessin : {e}")),
        }
    }
    fn render(&mut self, st: &Stage, w: f32, h: f32, scale: f32, f: impl FnOnce(&Painter)) -> Result<()> {
        let (pw, ph) = size(w, h, scale);
        st.paint(pw, ph, scale, f)?;
        unsafe {
            if self.s.is_none() || self.px != (pw, ph) {
                let s = st.gd.CreateDrawingSurface(
                    Size { Width: pw as f32, Height: ph as f32 },
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    DirectXAlphaMode::Premultiplied,
                )?;
                self.b.SetSurface(&s)?;
                self.s = Some(s);
                self.px = (pw, ph);
            }
            self.v.SetSize(v2(pw as f32 / scale, ph as f32 / scale))?;
            let si: ICompositionDrawingSurfaceInterop = self.s.as_ref().ok_or(E_FAIL)?.cast()?;
            let mut at = POINT::default();
            let tex: ID3D11Texture2D = si.BeginDraw(None, &mut at)?;
            let (x, y) = (at.x as u32, at.y as u32);
            let area = D3D11_BOX { left: x, top: y, front: 0, right: x + pw as u32, bottom: y + ph as u32, back: 1 };
            let d = st.dib.borrow();
            let d = d.as_ref().ok_or(E_FAIL)?;
            st.ctx.UpdateSubresource(&tex, 0, Some(&area), d.bits as _, d.w as u32 * 4, 0);
            si.EndDraw()
        }
    }
    pub fn clear(&mut self) {
        if self.s.take().is_some() {
            let _ = self.b.SetSurface(None::<&ICompositionSurface>);
        }
        (self.key, self.px) = (None, (0, 0));
    }
    pub fn empty(&self) -> bool {
        self.s.is_none()
    }
}
fn size(w: f32, h: f32, scale: f32) -> (i32, i32) {
    (((w * scale).ceil() as i32).clamp(1, 8192), ((h * scale).ceil() as i32).clamp(1, 8192))
}
