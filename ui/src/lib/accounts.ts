// Shape of /api/accounts.

export interface AccountWindow {
  label: string;
  period: string;
  remaining_percent: number | null;
  used_percent: number | null;
  resets_at?: number | null;
}

export interface ResetCredit {
  id?: string | null;
  title?: string | null;
  reset_type?: string | null;
  expires_at?: number | null;
}

export interface ResetCredits {
  available_count: number;
  credits: ResetCredit[];
}

// OpenAI only honours a banked reset while a covered allowance is below this.
const RESET_ELIGIBLE_BELOW = 80;

export const remaining = (w: AccountWindow) => w.remaining_percent ?? (w.used_percent == null ? null : 100 - w.used_percent);

export const needsReset = (windows: AccountWindow[]) =>
  windows.some((w) => (remaining(w) ?? 100) < RESET_ELIGIBLE_BELOW);

export interface AccountView {
  provider: "claude" | "codex" | "copilot";
  id: string;
  label: string;
  active: boolean;
  plan?: string | null;
  ok: boolean;
  detail?: string | null;
  windows: AccountWindow[];
  reset_credits?: ResetCredits | null;
}

export interface AccountsResponse {
  accounts: AccountView[];
}

export const PROVIDER_TITLE: Record<AccountView["provider"], string> = {
  claude: "Claude Code",
  codex: "Codex CLI",
  copilot: "GitHub Copilot",
};
