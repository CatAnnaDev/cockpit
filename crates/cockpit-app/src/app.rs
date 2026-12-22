use std::cell::{OnceCell, RefCell};

use cockpit_ui::{
    Canvas, Cue, Dashboard, FontAtlas, HEIGHT, PIXEL_FORMAT, Renderer, Touch, TouchPhase, WIDTH,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::{CGRect, CGSize};
use objc2_foundation::{
    NSDictionary, NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSSet, NSString,
};
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDrawable};
use objc2_quartz_core::{CACurrentMediaTime, CADisplayLink, CAMetalDrawable, CAMetalLayer};
use objc2_ui_kit::{
    UIApplication, UIApplicationDelegate, UIEvent, UIImpactFeedbackGenerator,
    UIImpactFeedbackStyle,
    UIInterfaceOrientationMask, UINotificationFeedbackGenerator, UINotificationFeedbackType,
    UIScreen, UITouch, UIView, UIViewController, UIWindow,
};

use crate::link::{Event, Link};

struct Scene {
    canvas: Canvas,
    renderer: Renderer,
    dashboard: Dashboard,
    link: Link,
    impact: Retained<UIImpactFeedbackGenerator>,
    heavy: Retained<UIImpactFeedbackGenerator>,
    notification: Retained<UINotificationFeedbackGenerator>,
}

impl Scene {
    fn play(&self, cue: Cue) {
        match cue {
            Cue::Tap => self.impact.impactOccurred(),
            Cue::Heavy => self.heavy.impactOccurred(),
            Cue::Success => {
                self.notification.notificationOccurred(UINotificationFeedbackType::Success);
            }
            Cue::Failure => {
                self.notification.notificationOccurred(UINotificationFeedbackType::Error);
            }
        }
    }

    fn receive(&mut self, now: f64) {
        while let Ok(event) = self.link.events.try_recv() {
            match event {
                Event::Message(message) => {
                    if let Some(cue) = self.dashboard.apply(message, now) {
                        self.play(cue);
                    }
                }
                Event::Disconnected => self.dashboard.disconnect(),
            }
        }
        self.flush();
    }

    fn advance(&mut self, now: f64) {
        if let Some(cue) = self.dashboard.advance(now) {
            self.play(cue);
        }
        self.flush();
    }

    fn touch(&mut self, touch: Touch) {
        if let Some(cue) = self.dashboard.touch(touch, CACurrentMediaTime()) {
            self.play(cue);
        }
        self.flush();
    }

    fn flush(&mut self) {
        for command in self.dashboard.take_commands() {
            self.link.send(&command);
        }
    }
}

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "CockpitView"]
    #[ivars = RefCell<Option<Scene>>]
    struct CockpitView;

    impl CockpitView {
        #[unsafe(method(layerClass))]
        fn layer_class() -> &'static AnyClass {
            CAMetalLayer::class()
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _link: &CADisplayLink) {
            self.render();
        }

        #[unsafe(method(touchesBegan:withEvent:))]
        fn touches_began(&self, touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {
            self.forward(touches, TouchPhase::Began);
        }

        #[unsafe(method(touchesMoved:withEvent:))]
        fn touches_moved(&self, touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {
            self.forward(touches, TouchPhase::Moved);
        }

        #[unsafe(method(touchesEnded:withEvent:))]
        fn touches_ended(&self, touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {
            self.forward(touches, TouchPhase::Ended);
        }

        #[unsafe(method(touchesCancelled:withEvent:))]
        fn touches_cancelled(&self, touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {
            self.forward(touches, TouchPhase::Cancelled);
        }
    }
);

impl CockpitView {
    #[allow(deprecated)]
    fn new(frame: CGRect, scale: f64, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(None));
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setContentScaleFactor(scale);
        let device = MTLCreateSystemDefaultDevice().expect("Metal device");
        let layer = this.metal_layer();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(PIXEL_FORMAT);
        layer.setOpaque(true);
        let canvas = Canvas::new(FontAtlas::new(scale as f32));
        let renderer = Renderer::new(device, &canvas.fonts).expect("Metal renderer");
        *this.ivars().borrow_mut() = Some(Scene {
            canvas,
            renderer,
            dashboard: Dashboard::default(),
            link: Link::start(),
            impact: UIImpactFeedbackGenerator::new(mtm),
            heavy: UIImpactFeedbackGenerator::initWithStyle(
                UIImpactFeedbackGenerator::alloc(mtm),
                UIImpactFeedbackStyle::Heavy,
            ),
            notification: UINotificationFeedbackGenerator::new(mtm),
        });
        this
    }

    fn metal_layer(&self) -> Retained<CAMetalLayer> {
        self.layer().downcast().expect("CAMetalLayer backing")
    }

    fn render(&self) {
        let mut scene = self.ivars().borrow_mut();
        let Some(scene) = scene.as_mut() else { return };
        let now = CACurrentMediaTime();
        scene.receive(now);
        scene.advance(now);
        let layer = self.metal_layer();
        let (bounds, scale) = (self.bounds(), self.contentScaleFactor());
        let size = CGSize::new(
            (bounds.size.width * scale).round(),
            (bounds.size.height * scale).round(),
        );
        if size.width < 1.0 || size.height < 1.0 {
            return;
        }
        if layer.drawableSize() != size {
            layer.setDrawableSize(size);
        }
        if let Some(artwork) = scene.dashboard.take_artwork() {
            scene.renderer.set_artwork(&artwork);
        }
        scene.dashboard.draw(&mut scene.canvas, now);
        let Some(drawable) = layer.nextDrawable() else { return };
        let presentable: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
        scene.renderer.render(&scene.canvas, &drawable.texture(), Some(presentable));
    }

    fn forward(&self, touches: &NSSet<UITouch>, phase: TouchPhase) {
        let Some(touch) = touches.anyObject() else { return };
        let point = touch.locationInView(Some(self));
        let size = self.bounds().size;
        let x = (point.x / size.width) as f32 * WIDTH;
        let y = (point.y / size.height) as f32 * HEIGHT;
        let force = (touch.force() / touch.maximumPossibleForce().max(1.0)) as f32;
        if let Some(scene) = self.ivars().borrow_mut().as_mut() {
            scene.touch(Touch { phase, x, y, force });
        }
    }
}

define_class!(
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "CockpitController"]
    struct CockpitController;

    impl CockpitController {
        #[unsafe(method(prefersStatusBarHidden))]
        fn prefers_status_bar_hidden(&self) -> bool {
            true
        }

        #[unsafe(method(supportedInterfaceOrientations))]
        fn supported_orientations(&self) -> UIInterfaceOrientationMask {
            UIInterfaceOrientationMask::Landscape
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CockpitDelegate"]
    #[ivars = OnceCell<Retained<UIWindow>>]
    struct CockpitDelegate;

    unsafe impl NSObjectProtocol for CockpitDelegate {}

    unsafe impl UIApplicationDelegate for CockpitDelegate {
        #[unsafe(method(application:didFinishLaunchingWithOptions:))]
        fn did_finish_launching(
            &self,
            application: &UIApplication,
            _options: Option<&NSDictionary<NSString, AnyObject>>,
        ) -> bool {
            self.launch(application);
            true
        }
    }

    impl CockpitDelegate {
        #[unsafe(method_id(init))]
        fn init(this: objc2::rc::Allocated<Self>) -> Retained<Self> {
            let this = this.set_ivars(OnceCell::new());
            unsafe { msg_send![super(this), init] }
        }
    }
);

impl CockpitDelegate {
    #[allow(deprecated)]
    fn launch(&self, application: &UIApplication) {
        let mtm = self.mtm();
        application.setIdleTimerDisabled(true);
        let screen = UIScreen::mainScreen(mtm);
        let bounds = screen.bounds();
        let window = UIWindow::initWithFrame(UIWindow::alloc(mtm), bounds);
        let view = CockpitView::new(bounds, screen.nativeScale(), mtm);
        let controller: Retained<CockpitController> =
            unsafe { msg_send![CockpitController::alloc(mtm), init] };
        controller.setView(Some(&view));
        window.setRootViewController(Some(&controller));
        window.makeKeyAndVisible();
        unsafe {
            let link = CADisplayLink::displayLinkWithTarget_selector(&view, sel!(tick:));
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
        }
        let _ = self.ivars().set(window);
    }
}

pub fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let delegate = NSString::from_class(CockpitDelegate::class());
    UIApplication::main(None, Some(&delegate), mtm);
}
