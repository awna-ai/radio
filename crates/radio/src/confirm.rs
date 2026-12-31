//! Radio's own confirmation of the person's steps: an alert it shows itself, outside the socket.
use crate::log::{Field, Log};
use radio_client::{HeldConvene, Member, Quote, Request};
use std::{
    collections::VecDeque,
    panic::{self, AssertUnwindSafe},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// One question Radio puts to the person on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub(crate) confirm_label: String,
    pub(crate) header: String,
    pub(crate) message: String,
}

/// How the person answered.
// Only the macOS alert gives every answer; elsewhere Radio shows no alert (`system`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Confirmed,
    Cancelled,
    TimedOut,
    Failed,
}

impl Answer {
    /// The answer's word in the log.
    fn word(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Failed => "failed",
        }
    }
}

/// Shows one alert and waits for its answer. Blocking; called only on the dialog thread.
pub(crate) type Confirm = dyn Fn(&Ask) -> Answer + Send + Sync;

/// The alert's timeout.
// Only the macOS alert reads it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const ALERT_TIMEOUT: Duration = Duration::from_secs(120);

/// How long Radio leaves the screen clear after one alert before it shows the next, so a quick
/// second click or key press meant for the first does not land on the second.
pub(crate) const ALERT_PAUSE: Duration = Duration::from_secs(1);

/// This computer's backend, or None where Radio cannot show an alert.
pub(crate) fn system() -> Option<Arc<Confirm>> {
    #[cfg(target_os = "macos")]
    {
        Some(Arc::new(macos::display))
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// A step the person asked for over the socket, waiting for their confirmation.
pub(crate) struct Step {
    /// What the step acts on, a held post's id, a mark or a write: one step for it waits at a time.
    pub(crate) about: String,
    pub(crate) kind: StepKind,
    pub(crate) ask: Ask,
}

/// What a confirmed step does, with what was asked at the time.
pub(crate) enum StepKind {
    Approve {
        body: Option<String>,
        leak_check: Option<String>,
        as_member: Option<Member>,
    },
    Decline,
    /// A change to one of the person's marks, with the members an agreement to work together
    /// covers, deleting what is left of a network, how this computer stands in one, or a founder's
    /// side of a link.
    Mark {
        request: Request,
        members: Option<Vec<String>>,
    },
    /// The person's own write into a room others may be in.
    Write(HumanWrite),
    /// A room or deliberation the person opens where others may be in it.
    Open(HumanRoom),
    /// A quote from another network's room that assistants may read, or that others get.
    Quote(HumanQuote),
    /// Computers let into a room, which they read from then on.
    Invite(Invitation),
}

/// Whom the person was asked to let in, and the room as it was then: only that very room, not a later
/// one of the same name, takes them.
pub(crate) struct Invitation {
    pub(crate) network: String,
    pub(crate) home: String,
    pub(crate) created: f64,
    pub(crate) room: String,
    pub(crate) computers: Vec<String>,
}

/// A quote as the person was shown it, and the room it goes into, as it was then.
pub(crate) struct HumanQuote {
    pub(crate) network: String,
    pub(crate) home: String,
    pub(crate) created: f64,
    pub(crate) room: String,
    pub(crate) author: Member,
    pub(crate) quote: Quote,
}

/// A write by the person, with the room as it was when they were asked: only that very room, not
/// a later one of the same name, takes it.
pub(crate) struct HumanWrite {
    pub(crate) network: String,
    pub(crate) home: String,
    pub(crate) created: f64,
    pub(crate) room: String,
    pub(crate) author: Member,
    pub(crate) text: HumanText,
}

/// What a write by the person says, cleaned as the room keeps it.
pub(crate) enum HumanText {
    Post {
        body: String,
    },
    StatusSet {
        key: String,
        line: String,
        expires_at: Option<f64>,
    },
    StatusClear {
        key: String,
    },
    /// A turn counts only in the round that was open when the person was asked.
    Turn {
        body: String,
        round: u32,
    },
}

/// A room the person opens, or a deliberation with its terms. Its id is not kept for it.
pub(crate) struct HumanRoom {
    pub(crate) network: String,
    pub(crate) shared_with: Option<String>,
    pub(crate) room: String,
    pub(crate) title: String,
    pub(crate) terms: Option<HeldConvene>,
}

impl StepKind {
    /// The op that asked for the step.
    pub(crate) fn op(&self) -> &'static str {
        match self {
            Self::Approve { .. } => "outbox_approve",
            Self::Decline => "outbox_decline",
            Self::Mark { request, .. } => match request {
                Request::NetworkScopeSet { .. } => "network_scope_set",
                Request::NetworkWorkTogetherSet { .. } => "network_work_together_set",
                Request::NetworkDirectSet { .. } => "network_direct_set",
                Request::NetworkLeftDelete { .. } => "network_left_delete",
                Request::NetworkLinkMark { .. } => "network_link_mark",
                Request::NetworkLinkRequest { .. } => "network_link_request",
                Request::NetworkLinkAccept { .. } => "network_link_accept",
                Request::NetworkNameSet { .. } => "network_name_set",
                Request::NetworkLeave { .. } => "network_leave",
                Request::NetworkForget { .. } => "network_forget",
                _ => "network_relay_known",
            },
            Self::Write(write) => match write.text {
                HumanText::Post { .. } => "post",
                HumanText::StatusSet { .. } => "status_set",
                HumanText::StatusClear { .. } => "status_clear",
                HumanText::Turn { .. } => "deliberation_turn",
            },
            Self::Open(open) if open.terms.is_some() => "deliberation_convene",
            Self::Open(_) => "create_room",
            Self::Quote(_) => "quote_post",
            Self::Invite(_) => "room_invite",
        }
    }

    /// True for the person's own writes, a room or deliberation they open included, and for an
    /// invitation, since another room is all an app needs to ask for one more.
    fn is_own_write(&self) -> bool {
        match self {
            Self::Write(_) | Self::Open(_) | Self::Quote(_) | Self::Invite(_) => true,
            Self::Approve { .. } | Self::Decline | Self::Mark { .. } => false,
        }
    }

    /// The room a write of the person's goes into.
    fn writes_into(&self) -> Option<&str> {
        match self {
            Self::Write(write) => Some(&write.room),
            Self::Quote(quote) => Some(&quote.room),
            // Nobody is in a room that is not open yet, and an invitation writes nothing.
            Self::Approve { .. }
            | Self::Decline
            | Self::Mark { .. }
            | Self::Open(_)
            | Self::Invite(_) => None,
        }
    }
}

/// The steps waiting for, or given, confirmation; in memory only, so dropped when Radio stops.
#[derive(Default)]
pub(crate) struct Queue {
    /// True while a dialog thread runs.
    pub(crate) showing: bool,
    /// What the step on screen acts on.
    pub(crate) on_screen: Option<OnScreen>,
    pub(crate) waiting: VecDeque<Step>,
    pub(crate) confirmed: VecDeque<Step>,
}

/// The most steps that wait for the person's confirmation behind the one on screen.
pub(crate) const WAITING_MAX: usize = 16;
/// The most of those places the person's own writes and invitations take. An app needs nothing but a new
/// text, status key, expiry or room to ask for another, so the rest are kept for steps on held
/// posts and marks, which can still take every place.
pub(crate) const OWN_WRITES_WAITING_MAX: usize = 8;

/// What the queue keeps of the step on screen, which the dialog thread holds.
pub(crate) struct OnScreen {
    about: String,
    writes_into: Option<String>,
}

impl Queue {
    /// True when a step for `about` waits, is on screen, or is confirmed and not applied yet.
    pub(crate) fn asked(&self, about: &str) -> bool {
        self.on_screen
            .as_ref()
            .is_some_and(|step| step.about == about)
            || self
                .waiting
                .iter()
                .chain(&self.confirmed)
                .any(|step| step.about == about)
    }

    /// True when a step like `kind` finds no place to wait.
    pub(crate) fn full(&self, kind: &StepKind) -> bool {
        let own = self.waiting.iter().filter(|step| step.kind.is_own_write());
        self.waiting.len() >= WAITING_MAX
            || kind.is_own_write() && own.count() >= OWN_WRITES_WAITING_MAX
    }

    /// True while a write of the person's into `room` waits, is on screen, or is confirmed and
    /// not applied yet.
    pub(crate) fn writes_into(&self, room: &str) -> bool {
        self.on_screen
            .as_ref()
            .and_then(|step| step.writes_into.as_deref())
            == Some(room)
            || self
                .waiting
                .iter()
                .chain(&self.confirmed)
                .any(|step| step.kind.writes_into() == Some(room))
    }
}

pub(crate) type Confirmations = Mutex<Queue>;

pub(crate) fn lock(confirmations: &Confirmations) -> std::sync::MutexGuard<'_, Queue> {
    confirmations.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The dialog thread: shows the waiting steps one at a time, oldest first, until none waits. It
/// lets `pause` pass after each alert, the last one too, so a step asked for meanwhile waits it out.
pub(crate) fn show_waiting(
    confirmations: &Confirmations,
    confirm: &Confirm,
    pause: Duration,
    log: &Log,
) {
    loop {
        let step = {
            let mut queue = lock(confirmations);
            let Some(step) = queue.waiting.pop_front() else {
                queue.showing = false;
                queue.on_screen = None;
                return;
            };
            queue.on_screen = Some(OnScreen {
                about: step.about.clone(),
                writes_into: step.kind.writes_into().map(str::to_owned),
            });
            step
        };
        // A backend that panics is an alert that failed: the thread goes on to the next step.
        let answer =
            panic::catch_unwind(AssertUnwindSafe(|| confirm(&step.ask))).unwrap_or(Answer::Failed);
        log.event(
            "confirm",
            answer.word(),
            &[("op", Field::Text(step.kind.op()))],
        );
        {
            let mut queue = lock(confirmations);
            queue.on_screen = None;
            if answer == Answer::Confirmed {
                queue.confirmed.push_back(step);
            }
        }
        std::thread::sleep(pause);
    }
}

/// The response's button is one of the four response values; the bits above them carry
/// check boxes and pop-ups (CFUserNotification.h).
#[cfg(any(target_os = "macos", test))]
const BUTTON_MASK: usize = 0x3;
/// kCFUserNotificationDefaultResponse, AlternateResponse and CancelResponse
/// (CFUserNotification.h); measured on macOS, the timeout answers the cancel response.
#[cfg(any(target_os = "macos", test))]
const DEFAULT: usize = 0;
#[cfg(any(target_os = "macos", test))]
const ALTERNATE: usize = 1;
#[cfg(any(target_os = "macos", test))]
const CANCEL: usize = 3;

/// The answer an alert's response flags give. Cancel is the default button, so Return or a
/// stray key press never confirms; the action is the alternate button.
#[cfg(any(target_os = "macos", test))]
fn answer_for(response: usize) -> Answer {
    match response & BUTTON_MASK {
        DEFAULT => Answer::Cancelled,
        ALTERNATE => Answer::Confirmed,
        CANCEL => Answer::TimedOut,
        _ => Answer::Failed,
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{ALERT_TIMEOUT, Answer, Ask, CANCEL, answer_for};
    use std::{ffi::c_void, ptr};

    // Signatures from the macOS SDK's CoreFoundation headers:
    // CFString.h: CFStringRef CFStringCreateWithBytes(CFAllocatorRef alloc, const UInt8 *bytes,
    //   CFIndex numBytes, CFStringEncoding encoding, Boolean isExternalRepresentation);
    // CFBase.h: void CFRelease(CFTypeRef cf);
    // CFUserNotification.h: SInt32 CFUserNotificationDisplayAlert(CFTimeInterval timeout,
    //   CFOptionFlags flags, CFURLRef iconURL, CFURLRef soundURL, CFURLRef localizationURL,
    //   CFStringRef alertHeader, CFStringRef alertMessage, CFStringRef defaultButtonTitle,
    //   CFStringRef alternateButtonTitle, CFStringRef otherButtonTitle,
    //   CFOptionFlags *responseFlags);
    // CFOptionFlags is unsigned long and CFIndex signed long (CFBase.h), CFTimeInterval double
    // (CFDate.h), CFStringEncoding UInt32 (CFString.h), SInt32 int and Boolean unsigned char
    // (MacTypes.h).
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
        fn CFUserNotificationDisplayAlert(
            timeout: f64,
            flags: usize,
            icon_url: *const c_void,
            sound_url: *const c_void,
            localization_url: *const c_void,
            alert_header: *const c_void,
            alert_message: *const c_void,
            default_button_title: *const c_void,
            alternate_button_title: *const c_void,
            other_button_title: *const c_void,
            response_flags: *mut usize,
        ) -> i32;
    }

    /// kCFStringEncodingUTF8 (CFString.h).
    const UTF8: u32 = 0x0800_0100;
    /// kCFUserNotificationCautionAlertLevel (CFUserNotification.h).
    const CAUTION: usize = 2;
    /// kCFUserNotificationNoDefaultButtonFlag (CFUserNotification.h).
    const NO_DEFAULT_BUTTON: usize = 1 << 5;

    /// A CFString this module created, released when dropped.
    struct CfString(*const c_void);

    impl CfString {
        fn new(text: &str) -> Option<Self> {
            let length = isize::try_from(text.len()).ok()?;
            // SAFETY: the pointer and length describe `text`'s live UTF-8 bytes, which
            // CoreFoundation copies; a null allocator is the default allocator.
            let string =
                unsafe { CFStringCreateWithBytes(ptr::null(), text.as_ptr(), length, UTF8, 0) };
            (!string.is_null()).then_some(Self(string))
        }
    }

    impl Drop for CfString {
        fn drop(&mut self) {
            // SAFETY: the string was created non-null by CFStringCreateWithBytes, which this
            // value owns, and it is released exactly once.
            unsafe { CFRelease(self.0) }
        }
    }

    /// Shows `ask` as a caution alert and waits for the answer. Cancel takes the default
    /// button's place (the one Return presses) and the action the alternate button's.
    pub(super) fn display(ask: &Ask) -> Answer {
        let strings = (
            CfString::new(&ask.header),
            CfString::new(&ask.message),
            CfString::new(&ask.confirm_label),
            CfString::new("Cancel"),
        );
        let (Some(header), Some(message), Some(confirm), Some(cancel)) = strings else {
            return Answer::Failed;
        };
        let mut response = CANCEL;
        // SAFETY: every string is a live CFString owned above; the null URLs and other button
        // are allowed by CFUserNotification.h; `response` is writable for the call.
        let code = unsafe {
            CFUserNotificationDisplayAlert(
                ALERT_TIMEOUT.as_secs_f64(),
                CAUTION | NO_DEFAULT_BUTTON,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                header.0,
                message.0,
                cancel.0,
                confirm.0,
                ptr::null(),
                &mut response,
            )
        };
        if code != 0 {
            return Answer::Failed;
        }
        answer_for(response)
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, answer_for};

    #[test]
    fn alert_answer_default_button_cancels() {
        assert_eq!(answer_for(0), Answer::Cancelled);
    }

    #[test]
    fn alert_answer_alternate_button_confirms() {
        assert_eq!(answer_for(1), Answer::Confirmed);
    }

    #[test]
    fn alert_answer_cancel_response_times_out() {
        assert_eq!(answer_for(3), Answer::TimedOut);
        assert_eq!(answer_for(3 | 1 << 8), Answer::TimedOut);
    }

    #[test]
    fn alert_answer_other_response_fails() {
        assert_eq!(answer_for(2), Answer::Failed);
    }
}
