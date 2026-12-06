//! A Windows compositor backdrop with an adjustable Gaussian blur.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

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
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsWindow};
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
    percent: Cell<Option<u8>>,
}

#[derive(Default)]
struct Backdrops {
    queue: Option<DispatcherQueueController>,
    compositor: Option<Compositor>,
    windows: HashMap<isize, Option<Backdrop>>,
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
            percent: Cell::new(None),
        };
        backdrop.resize(hwnd)?;
        Ok(backdrop)
    }

    fn resize(&self, hwnd: HWND) -> Result<()> {
        let mut rect = RECT::default();
        // SAFETY: The HWND belongs to the window being laid out and rect is a writable output.
        unsafe { GetClientRect(hwnd, &raw mut rect)? };
        self.visual.SetSize(Vector2 {
            X: (rect.right - rect.left) as f32,
            Y: (rect.bottom - rect.top) as f32,
        })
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

/// Fade in the host brush near zero, then adjust only the radius. Keeping a sharp
/// layer mixed in at normal strengths would leave background text readable even
/// through a large Gaussian blur.
fn blur_parameters(percent: u8) -> (f32, f32) {
    let percent = f32::from(percent.min(100));
    let fade = (percent / 15.).min(1.);
    let opacity = fade * fade * (3. - 2. * fade);
    (percent * 0.48, opacity)
}

/// Returns whether this window supports adjustable blur. Clear transparency is the fallback.
pub(crate) fn apply(handle: isize, amount: u8) -> bool {
    let hwnd = HWND(handle as *mut _);
    BACKDROPS.with_borrow_mut(|backdrops| {
        // SAFETY: IsWindow checks the handle without dereferencing it.
        backdrops
            .windows
            .retain(|handle, _| unsafe { IsWindow(Some(HWND(*handle as *mut _))).as_bool() });
        if amount > 0 && !backdrops.windows.contains_key(&handle) {
            let backdrop = backdrops.compositor().and_then(|c| Backdrop::new(c, hwnd));
            if backdrop.is_ok() {
                log::debug!("Adjustable backdrop initialized");
            }
            if let Err(error) = &backdrop {
                log::debug!("Adjustable backdrop unavailable: {error}");
            }
            backdrops.windows.insert(handle, backdrop.ok());
        }
        let Some(Some(backdrop)) = backdrops.windows.get(&handle) else {
            return false;
        };
        if backdrop.percent.get() == Some(amount) {
            return true;
        }
        let (radius, weight) = blur_parameters(amount);
        let result = if amount == 0 {
            backdrop.visual.SetIsVisible(false)
        } else {
            // Windows may pre-blur its host backdrop. Fade that layer in over the clear
            // background so a tiny radius cannot reveal the full effect all at once.
            backdrop
                .properties
                .InsertScalar(&HSTRING::from("Blur.Amount"), radius)
                .and_then(|()| backdrop.visual.SetOpacity(weight))
                .and_then(|()| backdrop.visual.SetIsVisible(true))
        };
        if let Err(error) = result {
            let _ = backdrop.visual.SetIsVisible(false);
            backdrop.percent.set(None);
            log::debug!("Could not apply adjustable backdrop: {error}");
            return false;
        }
        backdrop.percent.set(Some(amount));
        log::debug!("Adjustable backdrop set to {amount}% (layer opacity {weight:.2})");
        true
    })
}

#[cfg(test)]
#[test]
fn blur_strength_scales_across_the_full_range() {
    assert_eq!(blur_parameters(0), (0., 0.));
    let (radius, weight) = blur_parameters(1);
    assert!(radius > 0. && radius <= 0.5);
    assert!(weight > 0. && weight < 0.02);
    assert!(blur_parameters(5).1 > weight);
    assert_eq!(blur_parameters(15).1, 1.);
    assert_eq!(blur_parameters(30).1, 1.);
    assert!((blur_parameters(50).0 - 24.).abs() < f32::EPSILON * 16.);
    assert_eq!(blur_parameters(100).1, 1.);
}

pub(crate) fn resize(handle: isize) {
    BACKDROPS.with_borrow(|backdrops| {
        if let Some(Some(backdrop)) = backdrops.windows.get(&handle) {
            let _ = backdrop.resize(HWND(handle as *mut _));
        }
    });
}
