//! A Windows compositor backdrop with an adjustable Gaussian blur.
use std::cell::{Cell, RefCell};

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionEffectSourceParameter, CompositionPropertySet, CompositionRoundedRectangleGeometry,
    Compositor, SpriteVisual,
};
use windows::Win32::Foundation::{E_INVALIDARG, HWND, RECT};
use windows::Win32::Graphics::Direct2D::CLSID_D2D1GaussianBlur;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, Result, implement};
use windows_collections::IIterable;
use windows_numerics::Vector2;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlur {
    name: RefCell<HSTRING>,
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for GaussianBlur_Impl {}

impl IGraphicsEffect_Impl for GaussianBlur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        self.name.replace(name.clone());
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        // SAFETY: The compositor passes a NUL-terminated property name and writable output slots.
        unsafe {
            if name.to_string()? != "Amount" {
                return Err(E_INVALIDARG.into());
            }
            *index = 0;
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(0.)?,
            1 | 2 => PropertyValue::CreateUInt32(1)?,
            _ => return Err(E_INVALIDARG.into()),
        }
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(E_INVALIDARG.into())
        }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

struct Backdrop {
    _target: DesktopWindowTarget,
    visual: SpriteVisual,
    properties: CompositionPropertySet,
    extent: Cell<(i32, i32)>,
}

#[derive(Default)]
struct Backdrops {
    queue: Option<DispatcherQueueController>,
    compositor: Option<Compositor>,
}

thread_local! {
    static BACKDROPS: RefCell<Backdrops> = RefCell::new(Backdrops::default());
}

impl Backdrops {
    fn compositor(&mut self) -> Result<&Compositor> {
        if self.compositor.is_none() {
            if DispatcherQueue::GetForCurrentThread().is_err() {
                // SAFETY: Called on the UI thread, whose message loop runs for the app's lifetime.
                self.queue = Some(unsafe {
                    CreateDispatcherQueueController(DispatcherQueueOptions {
                        dwSize: size_of::<DispatcherQueueOptions>() as u32,
                        threadType: DQTYPE_THREAD_CURRENT,
                        apartmentType: DQTAT_COM_NONE,
                    })?
                });
            }
            self.compositor = Some(Compositor::new()?);
        }
        Ok(self.compositor.as_ref().expect("compositor initialized"))
    }
}

impl Backdrop {
    fn new(compositor: &Compositor, hwnd: HWND) -> Result<Self> {
        let enabled = BOOL(1);
        // SAFETY: The HWND is Gho's live window, and the attribute accepts a BOOL.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&raw const enabled).cast(),
                size_of::<BOOL>() as u32,
            )?;
        }
        let source_name = HSTRING::from("Backdrop");
        let gaussian: IGraphicsEffect = GaussianBlur {
            name: RefCell::new(HSTRING::from("Blur")),
            source: CompositionEffectSourceParameter::Create(&source_name)?.cast()?,
        }
        .into();
        let properties: IIterable<HSTRING> = vec![HSTRING::from("Blur.Amount")].into();
        let brush = compositor
            .CreateEffectFactoryWithProperties(&gaussian, &properties)?
            .CreateBrush()?;
        brush.SetSourceParameter(&source_name, &compositor.CreateHostBackdropBrush()?)?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&brush)?;
        visual.SetIsVisible(false)?;
        // SAFETY: Attach below GPUI's topmost DirectComposition surface on the same UI thread.
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, false)?
        };
        target.SetRoot(&visual)?;
        let backdrop = Self {
            _target: target,
            visual,
            properties: brush.Properties()?,
            extent: Cell::new((-1, -1)),
        };
        backdrop.resize(hwnd)?;
        Ok(backdrop)
    }

    fn resize(&self, hwnd: HWND) -> Result<()> {
        let mut rect = RECT::default();
        // SAFETY: The HWND belongs to the window being laid out and rect is a writable output.
        unsafe { GetClientRect(hwnd, &raw mut rect)? };
        let size = (rect.right - rect.left, rect.bottom - rect.top);
        if self.extent.get() != size && size.0 > 0 && size.1 > 0 {
            self.visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            self.extent.set(size);
        }
        Ok(())
    }
}

/// A native blur clipped to the popup card so its shadow gutters stay transparent.
pub(crate) struct PopupFrost {
    backdrop: Backdrop,
    shape: CompositionRoundedRectangleGeometry,
}

impl PopupFrost {
    pub(crate) fn new(handle: isize) -> Result<Self> {
        BACKDROPS.with_borrow_mut(|backdrops| {
            let compositor = backdrops.compositor()?;
            let backdrop = Backdrop::new(compositor, HWND(handle as *mut _))?;
            let shape = compositor.CreateRoundedRectangleGeometry()?;
            backdrop
                .visual
                .SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
            backdrop
                .properties
                .InsertScalar(&HSTRING::from("Blur.Amount"), 11.)?;
            Ok(Self { backdrop, shape })
        })
    }

    pub(crate) fn set_shape(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    ) -> Result<()> {
        self.shape.SetOffset(Vector2 { X: x, Y: y })?;
        self.shape.SetSize(Vector2 {
            X: width,
            Y: height,
        })?;
        self.shape.SetCornerRadius(Vector2 {
            X: radius,
            Y: radius,
        })?;
        self.backdrop.visual.SetSize(Vector2 {
            X: x + width,
            Y: y + height,
        })?;
        self.backdrop.visual.SetIsVisible(true)
    }
}

/// Windows already softens the host brush. Ease it in before growing the
/// Gaussian radius more aggressively at the frosted end of the slider.
fn blur_parameters(percent: u8) -> (f32, f32) {
    let t = f32::from(percent.min(100)) / 100.;
    let fade = (t / 0.35).min(1.);
    (48. * t * t, fade * fade * (3. - 2. * fade))
}

/// Owned by one window. The visual and target drop with their HWND, even
/// when the resident process stays alive. Only the compositor is shared.
#[derive(Default)]
pub(crate) struct WindowBackdrop {
    layer: Option<Backdrop>,
    transparent: Option<bool>,
    amount: u8,
    unavailable: bool,
}

impl WindowBackdrop {
    pub(crate) fn sync(&mut self, window: &gpui::Window, settings: &crate::settings::Settings) {
        let transparency = if settings.blur_enabled { settings.window_transparency } else { 0 };
        let transparent = transparency > 0;
        let amount = if transparent { settings.window_blur.min(100) } else { 0 };
        crate::theme::set_transparency(transparency);
        crate::theme::set_blur_color(settings.window_blur_color);
        if self.transparent != Some(transparent) {
            window.set_background_appearance(crate::theme::window_background());
            self.transparent = Some(transparent);
            self.unavailable = false;
        }
        if !settings.blur_enabled {
            self.amount = 0;
            self.layer = None;
            return;
        }
        if self.amount == amount || self.unavailable {
            return;
        }
        let Some(handle) = crate::explorer::Explorer::owner_from(window) else { return };
        if let Err(error) = self.update(HWND(handle as *mut _), amount) {
            self.layer = None;
            self.amount = 0;
            self.unavailable = true;
            log::debug!("Using clear frame until next material change: {error}");
        }
    }

    fn update(&mut self, hwnd: HWND, amount: u8) -> Result<()> {
        if amount == 0 {
            if let Some(layer) = &self.layer {
                layer.visual.SetIsVisible(false)?;
            }
        } else {
            if self.layer.is_none() {
                self.layer = Some(BACKDROPS.with_borrow_mut(|shared| {
                    Backdrop::new(shared.compositor()?, hwnd)
                })?);
            }
            let layer = self.layer.as_ref().expect("initialized above");
            let (radius, weight) = blur_parameters(amount);
            layer.properties.InsertScalar(&HSTRING::from("Blur.Amount"), radius)?;
            if self.amount == 0 || weight != blur_parameters(self.amount).1 {
                layer.visual.SetOpacity(weight)?;
            }
            if self.amount == 0 {
                layer.resize(hwnd)?;
                layer.visual.SetIsVisible(true)?;
            }
        }
        self.amount = amount;
        Ok(())
    }

    pub(crate) fn resize(&self, handle: isize) {
        if self.amount > 0 && let Some(layer) = &self.layer {
            let _ = layer.resize(HWND(handle as *mut _));
        }
    }
}

#[cfg(test)]
#[test]
fn blur_strength_scales_across_the_full_range() {
    assert_eq!(blur_parameters(0), (0., 0.));
    assert!(blur_parameters(1).1 < 0.005);
    assert!(blur_parameters(15).1 < 0.5);
    assert_eq!(blur_parameters(35).1, 1.);
    assert_eq!(blur_parameters(50), (12., 1.));
    assert_eq!(blur_parameters(100), (48., 1.));
    assert_eq!(blur_parameters(255), blur_parameters(100));
    for step in 1..=100 {
        let (r, w) = blur_parameters(step);
        let (prev_r, prev_w) = blur_parameters(step - 1);
        assert!(r > prev_r && r - prev_r < 1.);
        assert!((prev_w..=1.).contains(&w) && w - prev_w < 0.045);
    }
}
