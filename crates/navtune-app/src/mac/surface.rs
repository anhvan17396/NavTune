//! A view that shows one screen: draws it with Metal and hands it the mouse and the keyboard.

use std::cell::{Cell, OnceCell, RefCell};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSEvent, NSPanel, NSTrackingArea, NSTrackingAreaOptions, NSView, NSViewLayerContentsRedrawPolicy,
    NSWindowOcclusionState,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes};
use objc2_metal::{MTLCommandBuffer, MTLDrawable, MTLPixelFormat};
use objc2_quartz_core::{
    CADisplayLink, CAFrameRateRange, CALayer, CAMetalDrawable, CAMetalLayer, kCACornerCurveContinuous,
};

use super::menus;
use super::shell::Shell;
use crate::ui::UiAction;
use crate::ui::widgets::{Input, MenuRequest, Ui, UiMemory};

/// How far one notch of a mouse wheel scrolls.
const WHEEL_STEP: f64 = 16.0;
const SMOOTH: CAFrameRateRange = CAFrameRateRange { minimum: 30.0, maximum: 120.0, preferred: 60.0 };
/// Enough for meters and spectra, at half the work.
const CALM: CAFrameRateRange = CAFrameRateRange { minimum: 20.0, maximum: 30.0, preferred: 30.0 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Main,
    Flyout,
    Mini,
}

pub struct SurfaceIvars {
    screen: Screen,
    layer: Retained<CAMetalLayer>,
    link: OnceCell<Retained<CADisplayLink>>,
    input: Cell<Input>,
    memory: RefCell<UiMemory>,
    /// Frames to draw even if nothing on the screen moves by itself.
    frames_due: Cell<u32>,
}

define_class!(
    // SAFETY: NSView may be subclassed, and `SurfaceView` does not implement `Drop`.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SurfaceIvars]
    pub struct SurfaceView;

    // SAFETY: the signatures match the ones in NSView and NSResponder.
    impl SurfaceView {
        #[unsafe(method_id(makeBackingLayer))]
        fn make_backing_layer(&self) -> Retained<CALayer> {
            Retained::into_super(self.ivars().layer.clone())
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            self.ivars().screen == Screen::Main
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        /// The window appears or changes its size: the picture has to change in the same moment.
        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.draw(true);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.request_frames(1);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.request_frames(1);
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// Panels react to the first click even while another app is in front.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            self.ivars().screen != Screen::Main
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.move_pointer(event);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.move_pointer(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.move_pointer(event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if !self.ivars().input.get().is_down {
                self.forget_pointer();
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.move_pointer(event);
            self.change_input(|input| {
                input.is_down = true;
                input.pressed = true;
                input.double_clicked = event.clickCount() % 2 == 0;
            });
            let is_over_control = self.run_frame();
            if !is_over_control && let Some(shell) = Shell::get() {
                self.change_input(|input| input.is_down = false);
                shell.background_pressed(self.ivars().screen, event);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.move_pointer(event);
            self.change_input(|input| input.is_down = false);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let is_wheel = !event.hasPreciseScrollingDeltas();
            let step = if is_wheel { WHEEL_STEP } else { 1.0 };
            self.change_input(|input| {
                input.scroll.0 += (event.scrollingDeltaX() * step) as f32;
                input.scroll.1 += (event.scrollingDeltaY() * step) as f32;
                input.is_wheel = is_wheel;
            });
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let is_used = Shell::get().is_some_and(|shell| shell.key_pressed(self.ivars().screen, event));
            if !is_used {
                // SAFETY: passes the event on, as NSResponder asks for.
                unsafe { msg_send![super(self), keyDown: event] }
            }
        }

        #[unsafe(method(step:))]
        fn step(&self, link: &CADisplayLink) {
            let due = self.ivars().frames_due.get();
            let is_seen = self.window().is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible));
            let moves = Shell::get().is_some_and(|shell| shell.state.borrow().needs_animation());
            if !is_seen || (due == 0 && !moves) {
                link.setPaused(true);
                return;
            }
            self.ivars().frames_due.set(due.saturating_sub(1));
            let wanted = if due > 0 { SMOOTH } else { CALM };
            if link.preferredFrameRateRange().preferred != wanted.preferred {
                link.setPreferredFrameRateRange(wanted);
            }
            self.run_frame();
        }
    }

    unsafe impl NSObjectProtocol for SurfaceView {}
);

impl SurfaceView {
    /// `radius` rounds the corners of windows that have no frame of their own.
    pub fn new(screen: Screen, size: CGSize, radius: f64, mtm: MainThreadMarker) -> Retained<Self> {
        let layer = CAMetalLayer::new();
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setOpaque(screen == Screen::Main);
        // SAFETY: a constant string of Core Graphics.
        layer.setColorspace(CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).as_deref());
        let ivars = SurfaceIvars {
            screen,
            layer: layer.clone(),
            link: OnceCell::new(),
            input: Cell::new(Input::AWAY),
            memory: RefCell::default(),
            frames_due: Cell::new(1),
        };
        let this = Self::alloc(mtm).set_ivars(ivars);
        let frame = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size };
        // SAFETY: NSView's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setWantsLayer(true);
        // AppKit resets these when it takes over the layer.
        this.setClipsToBounds(true);
        layer.setCornerRadius(radius);
        // SAFETY: a constant string of Core Animation.
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        this.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);

        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner answers the mouse messages; the view removes the area before it goes away.
        // The view outlives the display link, which `stop` ends.
        unsafe {
            let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                CGRect::ZERO,
                options,
                Some(&this),
                None,
            );
            this.addTrackingArea(&area);
            let link = this.displayLinkWithTarget_selector(&this, sel!(step:));
            link.setPreferredFrameRateRange(SMOOTH);
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
            let _ = this.ivars().link.set(link);
        }
        this
    }

    /// Must be called before the window goes away: the display link keeps the view alive.
    pub fn stop(&self) {
        if let Some(link) = self.ivars().link.get() {
            link.invalidate();
        }
    }

    pub fn use_device(&self, device: &ProtocolObject<dyn objc2_metal::MTLDevice>) {
        self.ivars().layer.setDevice(Some(device));
    }

    /// Draws at least `count` more frames, as soon as the window is visible.
    pub fn request_frames(&self, count: u32) {
        let due = &self.ivars().frames_due;
        due.set(due.get().max(count));
        if let Some(link) = self.ivars().link.get() {
            link.setPaused(false);
        }
    }

    /// The pointer left, or something else took over the mouse.
    pub fn forget_pointer(&self) {
        self.change_input(|input| *input = Input::AWAY);
    }

    /// The second frame shows what the first one changed.
    fn change_input(&self, change: impl FnOnce(&mut Input)) {
        let mut input = self.ivars().input.get();
        change(&mut input);
        self.ivars().input.set(input);
        self.request_frames(2);
    }

    fn move_pointer(&self, event: &NSEvent) {
        let place = self.convertPoint_fromView(event.locationInWindow(), None);
        self.change_input(|input| (input.x, input.y) = (place.x as f32, place.y as f32));
    }

    /// Draws a frame and does what the user asked for in it. Returns whether the pointer is over a control.
    fn run_frame(&self) -> bool {
        let action = self.draw(false);
        let (is_over_control, menu) = {
            let mut memory = self.ivars().memory.borrow_mut();
            (memory.is_over_control, memory.menu.take())
        };
        let Some(shell) = Shell::get() else { return is_over_control };
        if let Some(action) = action {
            self.forget_pointer();
            shell.perform(action);
        }
        if let Some(menu) = menu {
            self.open_menu(&menu);
        }
        shell.settle();
        is_over_control
    }

    fn open_menu(&self, request: &MenuRequest) {
        let picked = menus::pick(&request.choices, self, request.anchor);
        // The menu swallowed the release of the mouse button.
        self.forget_pointer();
        if let Some(choice) = picked.and_then(|i| request.choices.get(i)) {
            self.ivars().memory.borrow_mut().choice = Some((request.id, choice.id.clone()));
        }
    }

    /// `in_transaction` shows the picture together with other changes to the window, such as its size.
    fn draw(&self, in_transaction: bool) -> Option<UiAction> {
        autoreleasepool(|_| {
            let shell = Shell::get()?;
            let ivars = self.ivars();
            let (layer, size) = (&ivars.layer, self.bounds().size);
            if size.width < 1.0 || size.height < 1.0 {
                return None;
            }
            let scale = self.window().map_or(2.0, |w| w.backingScaleFactor());
            let pixels = CGSize { width: (size.width * scale).round(), height: (size.height * scale).round() };
            if layer.drawableSize() != pixels || layer.contentsScale() != scale {
                layer.setContentsScale(scale);
                layer.setDrawableSize(pixels);
            }
            layer.setPresentsWithTransaction(in_transaction);
            let drawable = layer.nextDrawable()?;

            let (size, input) = ((size.width as f32, size.height as f32), ivars.input.get());
            let mut action = None;
            let commands = shell.with_gpu(|gpu| {
                let mut memory = ivars.memory.borrow_mut();
                gpu.encode(&drawable.texture(), size, scale as f32, |canvas| {
                    let mut ui = Ui::new(canvas, shell.theme(), input, &mut memory, size);
                    action = shell.draw_screen(ivars.screen, &mut ui);
                })
            })?;
            // What happened once must not happen again in the next frame.
            ivars.input.set(Input { pressed: false, double_clicked: false, scroll: (0.0, 0.0), ..input });
            if in_transaction {
                commands.commit();
                commands.waitUntilScheduled();
                drawable.present();
            } else {
                commands.presentDrawable(ProtocolObject::from_ref(&*drawable));
                commands.commit();
            }
            action
        })
    }
}

define_class!(
    /// A window without a frame. AppKit keeps the keyboard away from those unless they ask for it.
    // SAFETY: NSPanel may be subclassed, and `Panel` does not implement `Drop`.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Screen]
    pub struct Panel;

    // SAFETY: the signature matches the one in NSWindow.
    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            *self.ivars() == Screen::Flyout
        }
    }

    unsafe impl NSObjectProtocol for Panel {}
);

impl Panel {
    pub fn new(
        screen: Screen,
        frame: CGRect,
        style: objc2_app_kit::NSWindowStyleMask,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(screen);
        let buffered = objc2_app_kit::NSBackingStoreType::Buffered;
        // SAFETY: NSPanel's designated initializer.
        unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: buffered, defer: false]
        }
    }
}
