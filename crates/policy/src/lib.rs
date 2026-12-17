//! Preflight checks for the personal ChatGPT plan integration.
//!
//! The host must derive these facts from its pairing, consent and account
//! records. Never accept them as assertions made by the requesting device.
//! Passing a check does not establish a session or guarantee provider access.

#![forbid(unsafe_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Ask,
    Compose,
    AnalyzeImage,
    GenerateImage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Plan {
    #[default]
    Unavailable,
    SignInOnly,
    Authorized,
    LimitReached,
}

/// All fields refer to this request and the same authenticated owner.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    pub paired_to_owner: bool,
    pub plan: Plan,
    pub accepts_images: bool,
    pub approved_images: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Unpaired,
    PlanUnavailable,
    ConsentRequired,
    LimitReached,
    UnsupportedTask,
    MissingImage,
    ImageConsentRequired,
    ImagesUnsupported,
}

/// Check the complete outgoing payload, including attachments from history.
/// A denial stops this request. The caller must not try another billing route.
pub fn check(task: Task, contains_images: bool, context: Context) -> Result<(), Block> {
    if !context.paired_to_owner {
        return Err(Block::Unpaired);
    }
    match context.plan {
        Plan::Unavailable => return Err(Block::PlanUnavailable),
        Plan::SignInOnly => return Err(Block::ConsentRequired),
        Plan::LimitReached => return Err(Block::LimitReached),
        Plan::Authorized => {}
    }
    match task {
        Task::GenerateImage => return Err(Block::UnsupportedTask),
        Task::AnalyzeImage if !contains_images => return Err(Block::MissingImage),
        Task::Ask | Task::Compose | Task::AnalyzeImage => {}
    }
    if contains_images {
        if !context.approved_images {
            return Err(Block::ImageConsentRequired);
        }
        if !context.accepts_images {
            return Err(Block::ImagesUnsupported);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: Context = Context {
        paired_to_owner: true,
        plan: Plan::Authorized,
        accepts_images: true,
        approved_images: false,
    };

    #[test]
    fn unknown_or_unpaired_devices_are_blocked() {
        assert_eq!(
            check(Task::Ask, false, Context::default()),
            Err(Block::Unpaired)
        );
        let unpaired = Context {
            paired_to_owner: false,
            ..OWNER
        };
        assert_eq!(check(Task::Ask, false, unpaired), Err(Block::Unpaired));
    }

    #[test]
    fn sign_in_alone_does_not_authorize_spending() {
        let signed_in = Context {
            plan: Plan::SignInOnly,
            ..OWNER
        };
        assert_eq!(
            check(Task::Ask, false, signed_in),
            Err(Block::ConsentRequired)
        );
    }

    #[test]
    fn unavailable_or_exhausted_plans_stop_the_request() {
        for (plan, reason) in [
            (Plan::Unavailable, Block::PlanUnavailable),
            (Plan::LimitReached, Block::LimitReached),
        ] {
            assert_eq!(
                check(Task::Compose, false, Context { plan, ..OWNER }),
                Err(reason)
            );
        }
    }

    #[test]
    fn attachments_in_ordinary_requests_also_require_consent() {
        for task in [Task::Ask, Task::Compose] {
            assert_eq!(check(task, false, OWNER), Ok(()));
            assert_eq!(check(task, true, OWNER), Err(Block::ImageConsentRequired));
        }
    }

    #[test]
    fn image_analysis_requires_an_image_and_a_capable_model() {
        let approved = Context {
            approved_images: true,
            ..OWNER
        };
        let text_only = Context {
            accepts_images: false,
            ..approved
        };
        assert_eq!(
            check(Task::AnalyzeImage, false, approved),
            Err(Block::MissingImage)
        );
        assert_eq!(
            check(Task::AnalyzeImage, true, text_only),
            Err(Block::ImagesUnsupported)
        );
        assert_eq!(check(Task::AnalyzeImage, true, approved), Ok(()));
    }

    #[test]
    fn image_generation_is_out_of_scope_for_this_plan() {
        assert_eq!(
            check(Task::GenerateImage, false, OWNER),
            Err(Block::UnsupportedTask)
        );
    }
}
