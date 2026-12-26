//! A Windows compositor backdrop: the desktop behind the window, blurred by an
//! adjustable amount. The frame drawn over it decides how much of it shows.
use std::cell::RefCell;
use std::rc::Rc;

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionEffectSourceParameter, CompositionPropertySet, CompositionRoundedRectangleGeometry,
    CompositionEffectBrush, Compositor, SpriteVisual,
};
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::{E_INVALIDARG, HWND};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1ColorMatrix, CLSID_D2D1Composite, CLSID_D2D1GaussianBlur, CLSID_D2D1Opacity,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, Result, implement};
use windows_collections::IIterable;
use windows_numerics::Vector2;

/// One Direct2D effect described to the compositor, which builds and runs it.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    name: RefCell<HSTRING>,
    sources: Vec<IGraphicsEffectSource>,
    properties: Vec<IPropertyValue>,
    /// What the first property is called, for an effect that changes while it is shown.
    adjustable: Option<&'static str>,
}

impl Effect {
    /// Its "Amount" is the radius, set later through [`BLUR_AMOUNT`].
    fn blur(source: IGraphicsEffectSource) -> Result<IGraphicsEffect> {
        Ok(Self {
            id: CLSID_D2D1GaussianBlur,
            name: RefCell::new(HSTRING::from("Blur")),
            sources: vec![source],
            // Radius, balanced quality, and edges that repeat instead of fading out.
            properties: vec![
                PropertyValue::CreateSingle(0.)?.cast()?,
                PropertyValue::CreateUInt32(1)?.cast()?,
                PropertyValue::CreateUInt32(1)?.cast()?,
            ],
            adjustable: Some("Amount"),
        }
        .into())
    }

    /// Its "Opacity" is set later through [`STANDBY_OPACITY`].
    fn standby(source: IGraphicsEffectSource) -> Result<IGraphicsEffect> {
        Ok(Self {
            id: CLSID_D2D1Opacity,
            name: RefCell::new(HSTRING::from("Standby")),
            sources: vec![source],
            properties: vec![PropertyValue::CreateSingle(0.)?.cast()?],
            adjustable: Some("Opacity"),
        }
        .into())
    }

    fn over(below: IGraphicsEffectSource, above: IGraphicsEffectSource) -> Result<IGraphicsEffect> {
        Ok(Self {
            id: CLSID_D2D1Composite,
            name: RefCell::new(HSTRING::from("Over")),
            sources: vec![below, above],
            // Source over.
            properties: vec![PropertyValue::CreateUInt32(0)?.cast()?],
            adjustable: None,
        }
        .into())
    }

    fn saturation(source: IGraphicsEffectSource) -> Result<IGraphicsEffect> {
        Ok(Self {
            id: CLSID_D2D1ColorMatrix,
            name: RefCell::new(HSTRING::from("Saturation")),
            sources: vec![source],
            // Matrix, premultiplied alpha, and results kept within 0 to 1.
            properties: vec![
                PropertyValue::CreateSingleArray(&saturation_matrix())?.cast()?,
                PropertyValue::CreateUInt32(1)?.cast()?,
                PropertyValue::CreateBoolean(true)?.cast()?,
            ],
            adjustable: None,
        }
        .into())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        self.name.replace(name.clone());
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        // SAFETY: The compositor passes a NUL-terminated property name and writable output slots.
        unsafe {
            if self.adjustable != Some(name.to_string()?.as_str()) {
                return Err(E_INVALIDARG.into());
            }
            *index = 0;
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.properties.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.properties
            .get(index as usize)
            .cloned()
            .ok_or_else(|| E_INVALIDARG.into())
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources
            .get(index as usize)
            .cloned()
            .ok_or_else(|| E_INVALIDARG.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

const BLUR_AMOUNT: &str = "Blur.Amount";
const STANDBY_OPACITY: &str = "Standby.Opacity";
/// The frame's backing dulls the colors behind it; this brings them back.
const SATURATION: f32 = 1.2;

/// Direct2D's 5x4 color matrix: a row for each input channel (red, green, blue, alpha, 1).
/// Brightness stays as it is, so neither slider changes more than it says.
fn saturation_matrix() -> [f32; 20] {
    const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let mut matrix = [0.; 20];
    for (from, weight) in LUMINANCE.into_iter().enumerate() {
        for to in 0..3 {
            let own = if from == to { SATURATION } else { 0. };
            matrix[from * 4 + to] = (1. - SATURATION) * weight + own;
        }
    }
    matrix[15] = 1.;
    matrix
}

/// Which picture of the desktop a layer blurs.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// What is behind the window, sharp: the blur can start at nothing. Windows leaves it out while
    /// it animates a window to or from maximized or minimized; [`Source::Host`] is underneath for
    /// those moments, so the sharp desktop never flashes through.
    Behind,
    /// Windows' own backdrop, which arrives heavily blurred whatever is asked for.
    Host,
}

struct Backdrop {
    _target: DesktopWindowTarget,
    visual: SpriteVisual,
    properties: CompositionPropertySet,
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

fn backdrop_brush(compositor: &Compositor, source: Source) -> Result<CompositionEffectBrush> {
    let input = |name: &str| -> Result<IGraphicsEffectSource> {
        CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
    };
    let blurred = Effect::blur(input("Backdrop")?)?;
    let (effect, properties) = match source {
        Source::Host => (blurred, vec![HSTRING::from(BLUR_AMOUNT)]),
        Source::Behind => {
            let standby = Effect::standby(input("Host")?)?;
            let both = Effect::over(standby.cast()?, blurred.cast()?)?;
            (
                Effect::saturation(both.cast()?)?,
                vec![HSTRING::from(BLUR_AMOUNT), HSTRING::from(STANDBY_OPACITY)],
            )
        }
    };
    let properties: IIterable<HSTRING> = properties.into();
    let brush = compositor
        .CreateEffectFactoryWithProperties(&effect, &properties)?
        .CreateBrush()?;
    let host = compositor.CreateHostBackdropBrush()?;
    if source == Source::Behind {
        let behind = compositor.CreateBackdropBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), &behind)?;
        brush.SetSourceParameter(&HSTRING::from("Host"), &host)?;
    } else {
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), &host)?;
    }
    Ok(brush)
}

impl Backdrop {
    fn new(compositor: &Compositor, hwnd: HWND, source: Source) -> Result<Self> {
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
        let brush = backdrop_brush(compositor, source)?;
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
        Ok(Self {
            _target: target,
            visual,
            properties: brush.Properties()?,
        })
    }

    fn set_radius(&self, radius: f32) -> Result<()> {
        self.properties
            .InsertScalar(&HSTRING::from(BLUR_AMOUNT), radius)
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
            let backdrop = Backdrop::new(compositor, HWND(handle as *mut _), Source::Host)?;
            let shape = compositor.CreateRoundedRectangleGeometry()?;
            backdrop
                .visual
                .SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
            backdrop.set_radius(18.)?;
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

/// Radius of the blur (its standard deviation in pixels). What the eye sees follows the relative
/// change, so the steps are fine near clear and grow toward frosted.
fn blur_radius(percent: u8) -> f32 {
    60. * (f32::from(percent.min(100)) / 100.).powf(1.7)
}

/// Whether Windows draws see-through surfaces now. They are off with "Transparency effects" in
/// Windows Settings and while energy saver runs, and the desktop can't be blurred then.
pub(crate) fn effects_on() -> bool {
    thread_local! {
        static SETTINGS: Option<UISettings> = UISettings::new().ok();
    }
    SETTINGS.with(|settings| {
        settings
            .as_ref()
            .and_then(|settings| settings.AdvancedEffectsEnabled().ok())
            .unwrap_or(true)
    })
}

type Leaving = Rc<RefCell<Option<Backdrop>>>;

/// Lets go of a layer once the window has drawn its solid frame over it. Any sooner, and the
/// sharp desktop shows through the last see-through frame.
fn retire(layer: Backdrop, leaving: &Leaving, window: &gpui::Window) {
    leaving.replace(Some(layer));
    let leaving = Rc::clone(leaving);
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, _| drop(leaving.take()));
    });
}

/// Owned by one window. The visual and target drop with their HWND, even
/// when the resident process stays alive. Only the compositor is shared.
#[derive(Default)]
pub(crate) struct WindowBackdrop {
    layer: Option<Backdrop>,
    /// A layer on its way out. Windows allows one per window, so it is taken back when the frame
    /// turns see-through again before it is gone.
    leaving: Leaving,
    transparent: Option<bool>,
    amount: Option<u8>,
    /// The layer could not be made: the frame stays solid until blur is switched on again.
    unavailable: bool,
}

impl WindowBackdrop {
    pub(crate) fn sync(&mut self, window: &gpui::Window, settings: &crate::settings::Settings) {
        if !settings.blur_enabled {
            self.unavailable = false;
        }
        let allowed = settings.blur_enabled && effects_on() && !self.unavailable;
        let transparency = if allowed { settings.window_transparency } else { 0 };
        crate::theme::set_transparency(transparency);
        crate::theme::set_blur_color(settings.window_blur_color);
        // Once there, the layer stays while blur is on: at 0% the frame covers it by itself, so
        // the slider can pass 0 without anything being taken down and built again.
        let transparent = transparency > 0 || (allowed && self.layer.is_some());
        if self.transparent != Some(transparent) {
            window.set_background_appearance(crate::theme::window_background(transparent));
            self.transparent = Some(transparent);
        }
        if !transparent {
            self.amount = None;
            if let Some(layer) = self.layer.take() {
                retire(layer, &self.leaving, window);
            }
            return;
        }
        let amount = settings.window_blur.min(100);
        if self.amount == Some(amount) {
            return;
        }
        let Some(handle) = crate::explorer::Explorer::owner_from(window) else { return };
        if let Err(error) = self.update(HWND(handle as *mut _), amount) {
            log::warn!("Using a solid frame, the blur is unavailable: {error}");
            self.layer = None;
            self.unavailable = true;
            self.sync(window, settings);
        }
    }

    fn update(&mut self, hwnd: HWND, amount: u8) -> Result<()> {
        if self.layer.is_none() {
            self.layer = self.leaving.take();
        }
        if self.layer.is_none() {
            let layer = BACKDROPS.with_borrow_mut(|shared| {
                Backdrop::new(shared.compositor()?, hwnd, Source::Behind)
            })?;
            // The compositor keeps it as big as the window, also in the middle of a resize.
            layer.visual.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
            layer.visual.SetIsVisible(true)?;
            self.layer = Some(layer);
        }
        if let Some(layer) = &self.layer {
            layer.set_radius(blur_radius(amount))?;
            // A nearly clear window would look odd turning frosted for a moment.
            layer.properties.InsertScalar(
                &HSTRING::from(STANDBY_OPACITY),
                (f32::from(amount) / 30.).min(1.),
            )?;
        }
        self.amount = Some(amount);
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn blur_grows_evenly_from_clear_to_frosted() {
    assert_eq!(blur_radius(0), 0.);
    assert_eq!(blur_radius(100), 60.);
    assert_eq!(blur_radius(255), blur_radius(100));
    for step in 1..=100 {
        let change = blur_radius(step) - blur_radius(step - 1);
        assert!(change > 0. && change < 1.05, "{step}%: {change}");
    }
}

#[cfg(test)]
#[test]
fn saturation_leaves_brightness_alone() {
    let matrix = saturation_matrix();
    for gray in [0., 0.5, 1.] {
        for to in 0..3 {
            let out: f32 = (0..3).map(|from| gray * matrix[from * 4 + to]).sum();
            assert!((out - gray).abs() < 1e-5);
        }
    }
}
