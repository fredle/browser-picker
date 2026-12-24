//! UI Automation: what Narrator and other assistive programs see.
//!
//! The popup draws its own controls, so it also describes them. Windows calls
//! in on threads of its own; those calls only read a [`Snapshot`] made after
//! the last change, and anything they ask for is posted to the window.

// Windows' own names, used in patterns.
#![allow(non_upper_case_globals)]

use super::layout::{Layout, Rect};
use super::model::{Id, Model};
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, Result, implement};

/// What an assistive program asked for: `wparam` of the message given to
/// [`Uia::new`]; `lparam` is an [`encode`]d id.
pub const PRESS: usize = 0;
pub const FOCUS: usize = 1;
pub const REVEAL: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Button,
    List,
    Item,
    Check,
}

#[derive(Clone, Debug)]
struct Node {
    id: Id,
    kind: Kind,
    name: String,
    help: String,
    key: String,
    rect: Rect,
    visible: bool,
    enabled: bool,
    focusable: bool,
    /// The selected row, or a set tick.
    on: bool,
    /// Place among how many.
    place: (i32, i32),
}

#[derive(Default)]
pub struct Snapshot {
    title: String,
    nodes: Vec<Node>,
    focus: Option<Id>,
}

/// Row under List, private button under its row, the rest under the window.
fn parent(id: Id) -> Option<Id> {
    match id {
        Id::Row(_) => Some(Id::List),
        Id::Private(i) => Some(Id::Row(i)),
        _ => None,
    }
}

impl Snapshot {
    pub fn of(m: &Model, l: &Layout, scroll: i32) -> Snapshot {
        let t = m.texts;
        let stops = m.stops();
        let strips = m.strips();
        let mut nodes = Vec::new();
        let mut add = |id: Id, kind: Kind, name: String, key: &str| {
            let Some((rect, visible)) = l.rect_of(id, scroll) else {
                return;
            };
            let focusable = stops.contains(&id) || matches!(id, Id::Row(_) | Id::Private(_));
            nodes.push(Node {
                id,
                kind,
                name,
                help: String::new(),
                key: key.into(),
                rect,
                visible,
                enabled: m.enabled(id),
                focusable: focusable && id != Id::List,
                on: false,
                place: (0, 0),
            });
        };
        add(Id::Title, Kind::Text, t.open_link_in.into(), "");
        add(Id::More, Kind::Text, m.more_text().unwrap_or_default(), "");
        add(Id::Close, Kind::Button, t.close.into(), "Esc");
        add(Id::Host, Kind::Text, m.address.host.clone(), "");
        add(
            Id::Path,
            Kind::Text,
            if m.expanded {
                m.address.full.clone()
            } else {
                m.address.rest.clone()
            },
            "",
        );
        add(
            Id::Expand,
            Kind::Button,
            if m.expanded { t.less } else { t.full_link }.into(),
            "",
        );
        add(Id::Note, Kind::Text, m.note().unwrap_or_default(), "");
        for (i, s) in strips.iter().enumerate() {
            add(
                Id::Strip(i),
                if s.settings { Kind::Button } else { Kind::Text },
                s.text.clone(),
                "",
            );
        }
        add(Id::List, Kind::List, t.browsers.into(), "");
        for (i, r) in m.rows.iter().enumerate() {
            let key = if i < 10 {
                ((i + 1) % 10).to_string()
            } else {
                String::new()
            };
            add(Id::Row(i), Kind::Item, r.spoken(), &key);
            if r.choice.private.is_some() {
                add(
                    Id::Private(i),
                    Kind::Button,
                    format!("{}: {}", t.open_private, r.spoken()),
                    "P",
                );
            }
        }
        add(Id::Always, Kind::Check, m.always_text(&m.site), "A");
        add(
            Id::RuleNote,
            Kind::Text,
            m.rule_note().unwrap_or_default(),
            "",
        );
        add(
            Id::Copy,
            Kind::Button,
            if m.copied { t.copied } else { t.copy_link }.into(),
            "Ctrl+C",
        );
        add(Id::Rules, Kind::Button, t.rules_button.into(), "");
        add(Id::Update, Kind::Button, t.update_ready.into(), "");
        add(Id::Hint, Kind::Text, t.hint_shift.into(), "");
        for n in &mut nodes {
            match n.id {
                Id::Row(i) => {
                    n.on = i == m.selected;
                    n.place = (i as i32 + 1, m.rows.len() as i32);
                    n.help = m.rows[i].choice.email.clone().unwrap_or_default();
                }
                Id::Always => {
                    n.on = m.always;
                    n.help = m.rule_note().unwrap_or_default();
                }
                _ => {}
            }
        }
        let focus = if m.focus == Id::List {
            (!m.rows.is_empty()).then_some(Id::Row(m.selected))
        } else {
            Some(m.focus)
        };
        Snapshot {
            title: m.title(),
            nodes,
            focus,
        }
    }

    fn node(&self, id: Id) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn children(&self, of: Option<Id>) -> impl DoubleEndedIterator<Item = Id> + '_ {
        self.nodes
            .iter()
            .map(|n| n.id)
            .filter(move |id| parent(*id) == of)
    }

    fn walk(&self, from: Option<Id>, to: NavigateDirection) -> Option<Option<Id>> {
        let beside = |back: bool| {
            let me = from?;
            let family: Vec<Id> = self.children(parent(me)).collect();
            let at = family.iter().position(|i| *i == me)?;
            let next = if back { at.checked_sub(1)? } else { at + 1 };
            family.get(next).copied().map(Some)
        };
        match to {
            NavigateDirection_Parent => from.map(parent),
            NavigateDirection_FirstChild => self.children(from).next().map(Some),
            NavigateDirection_LastChild => self.children(from).next_back().map(Some),
            NavigateDirection_NextSibling => beside(false),
            NavigateDirection_PreviousSibling => beside(true),
            _ => None,
        }
    }
}

const PLAIN: [Id; 14] = [
    Id::Title,
    Id::More,
    Id::Close,
    Id::Host,
    Id::Path,
    Id::Expand,
    Id::Note,
    Id::List,
    Id::Always,
    Id::RuleNote,
    Id::Copy,
    Id::Rules,
    Id::Update,
    Id::Hint,
];

pub fn encode(id: Id) -> i32 {
    match id {
        Id::Strip(i) => 0x1000 + i as i32,
        Id::Row(i) => 0x10_0000 + i as i32,
        Id::Private(i) => 0x20_0000 + i as i32,
        _ => PLAIN
            .iter()
            .position(|p| *p == id)
            .map_or(0, |i| i as i32 + 1),
    }
}

pub fn decode(n: i32) -> Option<Id> {
    match n {
        1..=0xfff => PLAIN.get(n as usize - 1).copied(),
        0x1000..=0x1fff => Some(Id::Strip(n as usize - 0x1000)),
        0x10_0000..=0x1f_ffff => Some(Id::Row(n as usize - 0x10_0000)),
        0x20_0000..=0x2f_ffff => Some(Id::Private(n as usize - 0x20_0000)),
        _ => None,
    }
}

struct Shared {
    window: isize,
    message: u32,
    now: Mutex<Snapshot>,
}

impl Shared {
    fn hwnd(&self) -> HWND {
        HWND(self.window as _)
    }

    fn now(&self) -> MutexGuard<'_, Snapshot> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(&self, what: usize, id: Id) -> Result<()> {
        unsafe {
            PostMessageW(
                Some(self.hwnd()),
                self.message,
                WPARAM(what),
                LPARAM(encode(id) as isize),
            )
        }
    }
}

/// The window's side: publishes changes and tells who is listening.
#[derive(Clone)]
pub struct Uia(Arc<Shared>);

impl Uia {
    pub fn new(window: HWND, message: u32) -> Uia {
        Uia(Arc::new(Shared {
            window: window.0 as isize,
            message,
            now: Mutex::default(),
        }))
    }

    /// Answers `WM_GETOBJECT`.
    pub fn answer(&self, w: WPARAM, l: LPARAM) -> LRESULT {
        let root: IRawElementProviderSimple = Root(self.0.clone()).into();
        unsafe { UiaReturnRawElementProvider(self.0.hwnd(), w, l, &root) }
    }

    /// Replaces the snapshot and announces what is different.
    pub fn publish(&self, new: Snapshot) {
        let old = std::mem::replace(&mut *self.0.now(), new);
        if !unsafe { UiaClientsAreListening() }.as_bool() {
            return;
        }
        let (focus, tick, selected) = {
            let now = self.0.now();
            let on = |s: &Snapshot, id| s.node(id).map(|n| n.on);
            let selected = |s: &Snapshot| {
                s.nodes
                    .iter()
                    .find(|n| n.kind == Kind::Item && n.on)
                    .map(|n| n.id)
            };
            (
                now.focus.filter(|_| now.focus != old.focus),
                on(&now, Id::Always).filter(|t| on(&old, Id::Always).is_some_and(|o| o != *t)),
                selected(&now).filter(|_| selected(&now) != selected(&old)),
            )
        };
        let element = |id| -> IRawElementProviderSimple {
            Element {
                shared: self.0.clone(),
                id,
            }
            .into()
        };
        unsafe {
            if let Some(id) = selected {
                let _ =
                    UiaRaiseAutomationEvent(&element(id), UIA_SelectionItem_ElementSelectedEventId);
            }
            if let Some(id) = focus {
                let _ = UiaRaiseAutomationEvent(&element(id), UIA_AutomationFocusChangedEventId);
            }
            if let Some(on) = tick {
                let state = |on| {
                    VARIANT::from(if on {
                        ToggleState_On.0
                    } else {
                        ToggleState_Off.0
                    })
                };
                let _ = UiaRaiseAutomationPropertyChangedEvent(
                    &element(Id::Always),
                    UIA_ToggleToggleStatePropertyId,
                    &state(!on),
                    &state(on),
                );
            }
        }
    }

    /// Has a screen reader say something now, such as an error.
    pub fn announce(&self, text: &str) {
        let root: IRawElementProviderSimple = Root(self.0.clone()).into();
        unsafe {
            let _ = UiaRaiseNotificationEvent(
                &root,
                NotificationKind_Other,
                NotificationProcessing_All,
                &BSTR::from(text),
                &BSTR::from("BrowserPicker"),
            );
        }
    }

    /// The window is going: nobody may keep what we handed out.
    pub fn close(&self) {
        let root: IRawElementProviderSimple = Root(self.0.clone()).into();
        unsafe {
            UiaReturnRawElementProvider(self.0.hwnd(), WPARAM(0), LPARAM(0), None);
            let _ = UiaDisconnectProvider(&root);
        }
    }
}

fn gone() -> Error {
    HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn array_of_numbers(numbers: &[i32]) -> Result<*mut SAFEARRAY> {
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, numbers.len() as u32);
        for (i, n) in numbers.iter().enumerate() {
            SafeArrayPutElement(array, &(i as i32), (n as *const i32).cast())?;
        }
        Ok(array)
    }
}

fn fragment(shared: &Arc<Shared>, id: Option<Id>) -> IRawElementProviderFragment {
    match id {
        Some(id) => Element {
            shared: shared.clone(),
            id,
        }
        .into(),
        None => Root(shared.clone()).into(),
    }
}

/// The window itself.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root(Arc<Shared>);

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            UIA_NamePropertyId => VARIANT::from(self.0.now().title.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(UIA_WindowControlTypeId.0),
            UIA_IsDialogPropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.0.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let next = self.0.now().walk(None, to).flatten();
        next.map(|id| fragment(&self.0, Some(id)))
            .ok_or_else(Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut()) // Windows makes one for a window.
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default()) // Likewise.
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0.clone()).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut p = POINT {
            x: x as i32,
            y: y as i32,
        };
        unsafe { ScreenToClient(self.0.hwnd(), &mut p).ok()? };
        let now = self.0.now();
        // The smallest thing there: a button lies on its row, a row in the list.
        let hit = now
            .nodes
            .iter()
            .filter(|n| n.visible && n.rect.contains(p.x, p.y))
            .min_by_key(|n| n.rect.w as i64 * n.rect.h as i64)
            .map(|n| n.id);
        drop(now);
        Ok(fragment(&self.0, hit))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focus = self.0.now().focus;
        focus
            .map(|id| fragment(&self.0, Some(id)))
            .ok_or_else(Error::empty)
    }
}

/// Anything in the window.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    ISelectionProvider,
    ISelectionItemProvider,
    IScrollItemProvider
)]
#[derive(Clone)]
struct Element {
    shared: Arc<Shared>,
    id: Id,
}

impl Element {
    fn node(&self) -> Result<Node> {
        self.shared.now().node(self.id).cloned().ok_or_else(gone)
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let kind = self.node()?.kind;
        let me = Element {
            shared: self.shared.clone(),
            id: self.id,
        };
        match (pattern, kind) {
            (UIA_InvokePatternId, Kind::Button | Kind::Item) => IInvokeProvider::from(me).cast(),
            (UIA_TogglePatternId, Kind::Check) => IToggleProvider::from(me).cast(),
            (UIA_SelectionPatternId, Kind::List) => ISelectionProvider::from(me).cast(),
            (UIA_SelectionItemPatternId, Kind::Item) => ISelectionItemProvider::from(me).cast(),
            (UIA_ScrollItemPatternId, Kind::Item) => IScrollItemProvider::from(me).cast(),
            _ => Err(Error::empty()),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let n = self.node()?;
        let text = |s: &str| {
            if s.is_empty() {
                VARIANT::default()
            } else {
                VARIANT::from(s)
            }
        };
        Ok(match property {
            UIA_NamePropertyId => VARIANT::from(n.name.as_str()),
            UIA_HelpTextPropertyId => text(&n.help),
            UIA_AcceleratorKeyPropertyId => text(&n.key),
            UIA_AutomationIdPropertyId => VARIANT::from(format!("{:?}", n.id).as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(
                match n.kind {
                    Kind::Text => UIA_TextControlTypeId,
                    Kind::Button => UIA_ButtonControlTypeId,
                    Kind::List => UIA_ListControlTypeId,
                    Kind::Item => UIA_ListItemControlTypeId,
                    Kind::Check => UIA_CheckBoxControlTypeId,
                }
                .0,
            ),
            UIA_IsEnabledPropertyId => VARIANT::from(n.enabled),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(n.focusable && n.enabled),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(self.shared.now().focus == Some(n.id)),
            UIA_IsOffscreenPropertyId => VARIANT::from(!n.visible),
            UIA_PositionInSetPropertyId if n.place.0 > 0 => VARIANT::from(n.place.0),
            UIA_SizeOfSetPropertyId if n.place.0 > 0 => VARIANT::from(n.place.1),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let next = self.shared.now().walk(Some(self.id), to);
        next.map(|id| fragment(&self.shared, id))
            .ok_or_else(Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        array_of_numbers(&[UiaAppendRuntimeId as i32, encode(self.id)])
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let r = self.node()?.rect;
        let mut p = POINT { x: r.x, y: r.y };
        unsafe { ClientToScreen(self.shared.hwnd(), &mut p).ok()? };
        Ok(UiaRect {
            left: p.x as f64,
            top: p.y as f64,
            width: r.w as f64,
            height: r.h as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.shared.ask(FOCUS, self.id)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.shared.clone()).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.node()?;
        self.shared.ask(PRESS, self.id)
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        if !self.node()?.enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        self.shared.ask(PRESS, self.id)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(if self.node()?.on {
            ToggleState_On
        } else {
            ToggleState_Off
        })
    }
}

impl ISelectionProvider_Impl for Element_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let selected = self
            .shared
            .now()
            .nodes
            .iter()
            .find(|n| n.kind == Kind::Item && n.on)
            .map(|n| n.id);
        unsafe {
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, selected.is_some() as u32);
            if let Some(id) = selected {
                let item: IRawElementProviderSimple = Element {
                    shared: self.shared.clone(),
                    id,
                }
                .into();
                SafeArrayPutElement(array, &0, item.as_raw())?;
            }
            Ok(array)
        }
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(true.into())
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.shared.ask(FOCUS, self.id)
    }

    fn AddToSelection(&self) -> Result<()> {
        if self.node()?.on {
            Ok(())
        } else {
            Err(E_INVALIDARG.into())
        }
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(E_INVALIDARG.into())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.node()?.on.into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(Element {
            shared: self.shared.clone(),
            id: Id::List,
        }
        .into())
    }
}

impl IScrollItemProvider_Impl for Element_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        self.shared.ask(REVEAL, self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{
        Scale, layout,
        tests::{Fake, crowded},
    };
    use super::*;
    use browser_picker_core::lang::Lang;

    #[test]
    fn the_tree_can_be_walked() {
        let scale = Scale { dpi: 96, text: 1.0 };
        let m = crowded(Lang::En, 4);
        let s = Snapshot::of(&m, &layout(&m, &Fake(scale), scale, (4000, 4000)), 0);
        let mut seen = Vec::new();
        fn visit(s: &Snapshot, at: Option<Id>, seen: &mut Vec<Id>) {
            let mut child = s.walk(at, NavigateDirection_FirstChild);
            while let Some(Some(id)) = child {
                assert_eq!(s.walk(Some(id), NavigateDirection_Parent), Some(at));
                seen.push(id);
                visit(s, Some(id), seen);
                child = s.walk(Some(id), NavigateDirection_NextSibling);
            }
        }
        visit(&s, None, &mut seen);
        assert_eq!(seen.len(), s.nodes.len(), "everything is reachable");
        assert!(
            s.nodes.iter().all(|n| !n.name.is_empty()),
            "everything has a name"
        );
        for id in seen {
            assert_eq!(decode(encode(id)), Some(id));
        }
        let row = s.node(Id::Row(0)).unwrap();
        assert_eq!(
            (row.name.as_str(), row.on, row.place),
            ("Work, Chrome", true, (1, 4))
        );
        assert_eq!(s.focus, Some(Id::Row(0)));
        assert_eq!(
            s.walk(Some(Id::Private(0)), NavigateDirection_Parent),
            Some(Some(Id::Row(0)))
        );
        assert_eq!(s.walk(None, NavigateDirection_Parent), None);
        assert_eq!((decode(0), decode(-5)), (None, None));
    }
}
