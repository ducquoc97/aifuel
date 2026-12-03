// Shape of /api/accounts.

export interface AccountWindow {
  label: string;
  period: string;
  remaining_percent: number | null;
  used_percent: number | null;
  resets_at?: number | null;
}

export interface AccountView {
  provider: "claude" | "codex" | "copilot";
  id: string;
  label: string;
  active: boolean;
  plan?: string | null;
  ok: boolean;
  detail?: string | null;
  windows: AccountWindow[];
}

export interface AccountsResponse {
  accounts: AccountView[];
}

export const PROVIDER_TITLE: Record<AccountView["provider"], string> = {
  claude: "Claude Code",
  codex: "Codex CLI",
  copilot: "GitHub Copilot",
};
