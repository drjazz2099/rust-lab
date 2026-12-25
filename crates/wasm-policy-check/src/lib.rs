//! Deterministic pre-execution guardrail for agent tool calls.
//!
//! Designed with zero filesystem, clock, or network access so it compiles cleanly to
//! `wasm32-unknown-unknown` and can be embedded inside an enclave or sandboxed host.

#![cfg_attr(target_arch = "wasm32", no_std)]

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    RequireApproval(Reason),
    Deny(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ToolNotAllowed,
    ContainsUnredactedPii,
    BudgetExceeded,
    HighRiskAction,
}

#[derive(Debug, Clone, Copy)]
pub struct Policy<'a> {
    pub allowed_tools: &'a [&'a str],
    pub high_risk_tools: &'a [&'a str],
    pub max_cost_cents: u32,
    pub block_pii: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolCall<'a> {
    pub tool_name: &'a str,
    pub estimated_cost_cents: u32,
    pub contains_pii: bool,
    pub human_approved: bool,
}

/// Pure, deterministic evaluation with zero side effects.
pub fn evaluate(policy: &Policy<'_>, call: &ToolCall<'_>) -> Decision {
    if !policy.allowed_tools.iter().any(|t| *t == call.tool_name) {
        return Decision::Deny(Reason::ToolNotAllowed);
    }
    if policy.block_pii && call.contains_pii {
        return Decision::Deny(Reason::ContainsUnredactedPii);
    }
    if call.estimated_cost_cents > policy.max_cost_cents {
        return Decision::Deny(Reason::BudgetExceeded);
    }
    if policy.high_risk_tools.iter().any(|t| *t == call.tool_name) && !call.human_approved {
        return Decision::RequireApproval(Reason::HighRiskAction);
    }
    Decision::Allow
}

/// Minimal C-ABI entry point for WASM hosts:
/// returns `0` = Allow, `1` = RequireApproval, `2` = Deny (budget), `3` = Deny (PII), `4` = Deny (tool).
#[no_mangle]
pub extern "C" fn check_call_abi(
    tool_allowed: u8,
    high_risk: u8,
    contains_pii: u8,
    human_approved: u8,
    cost_cents: u32,
    max_cost_cents: u32,
) -> u8 {
    if tool_allowed == 0 {
        return 4;
    }
    if contains_pii != 0 {
        return 3;
    }
    if cost_cents > max_cost_cents {
        return 2;
    }
    if high_risk != 0 && human_approved == 0 {
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: Policy<'static> = Policy {
        allowed_tools: &["read_doc", "search_kb", "send_email"],
        high_risk_tools: &["send_email"],
        max_cost_cents: 50,
        block_pii: true,
    };

    #[test]
    fn allows_safe_low_cost_call() {
        let call = ToolCall {
            tool_name: "search_kb",
            estimated_cost_cents: 12,
            contains_pii: false,
            human_approved: false,
        };
        assert_eq!(evaluate(&POLICY, &call), Decision::Allow);
    }

    #[test]
    fn denies_unknown_tool_pii_and_overbudget() {
        assert_eq!(
            evaluate(
                &POLICY,
                &ToolCall {
                    tool_name: "drop_db",
                    estimated_cost_cents: 1,
                    contains_pii: false,
                    human_approved: true,
                }
            ),
            Decision::Deny(Reason::ToolNotAllowed)
        );
        assert_eq!(
            evaluate(
                &POLICY,
                &ToolCall {
                    tool_name: "read_doc",
                    estimated_cost_cents: 1,
                    contains_pii: true,
                    human_approved: true,
                }
            ),
            Decision::Deny(Reason::ContainsUnredactedPii)
        );
        assert_eq!(
            evaluate(
                &POLICY,
                &ToolCall {
                    tool_name: "read_doc",
                    estimated_cost_cents: 75,
                    contains_pii: false,
                    human_approved: true,
                }
            ),
            Decision::Deny(Reason::BudgetExceeded)
        );
    }

    #[test]
    fn requires_approval_for_high_risk_until_signed_off() {
        let unapproved = ToolCall {
            tool_name: "send_email",
            estimated_cost_cents: 5,
            contains_pii: false,
            human_approved: false,
        };
        assert_eq!(evaluate(&POLICY, &unapproved), Decision::RequireApproval(Reason::HighRiskAction));

        let approved = ToolCall { human_approved: true, ..unapproved };
        assert_eq!(evaluate(&POLICY, &approved), Decision::Allow);
        assert_eq!(check_call_abi(1, 1, 0, 0, 5, 50), 1);
        assert_eq!(check_call_abi(1, 1, 0, 1, 5, 50), 0);
    }
}
