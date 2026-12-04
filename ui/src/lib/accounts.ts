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

export interface AutoEvent {
  at: number;
  from?: string;
  to?: string;
  exhausted?: boolean;
  next_reset?: number;
}

export interface AutoRotate {
  enabled: boolean;
  threshold_remaining: number;
  pool: string[] | null;
  last: AutoEvent | null;
}

export type AutoSettings = Record<AccountView["provider"], AutoRotate>;

export const AUTO_INTERVAL = { min: 10, max: 3600 };
export const AUTO_THRESHOLD = { min: 0, max: 99 };

export interface AccountsResponse {
  accounts: AccountView[];
  auto: AutoSettings;
  auto_interval_seconds: number;
}

export const PROVIDER_TITLE: Record<AccountView["provider"], string> = {
  claude: "Claude Code",
  codex: "Codex CLI",
  copilot: "GitHub Copilot",
};
