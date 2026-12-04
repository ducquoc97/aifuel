// Shape of /api/accounts and its merge into the Usage page's provider cards.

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
  selection: string;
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

interface CardResult {
  key: string;
  name: string;
  plan?: string;
  source?: string;
  detail?: string;
  windows?: AccountWindow[];
}

export interface Card {
  id: string;
  result: CardResult;
  active: boolean;
}

// One card per registered account, active first, in place of the provider's
// single default-login card. With no registered accounts the list is
// returned unchanged.
export function accountCards(
  providers: CardResult[],
  accounts: AccountsResponse | null,
): Card[] {
  const registered = accounts?.accounts ?? [];
  const cards: Card[] = [];
  const expanded = new Set<string>();
  for (const p of providers) {
    const own = registered.filter((a) => a.provider === p.key);
    if (own.length === 0) {
      cards.push({ id: p.key, result: p, active: false });
      continue;
    }
    expanded.add(p.key);
    cards.push(...own.map(accountCard));
  }
  // Accounts whose provider has no default-login card yet still show.
  for (const key of ["claude", "codex", "copilot"] as const) {
    const own = registered.filter((a) => a.provider === key);
    if (!expanded.has(key) && own.length) cards.push(...own.map(accountCard));
  }
  return cards;
}

function accountCard(a: AccountView): Card {
  return {
    id: `${a.provider}:${a.id}`,
    active: a.active,
    result: {
      key: a.provider,
      name: `${PROVIDER_TITLE[a.provider]} · ${a.label}`,
      plan: a.plan ?? undefined,
      source: a.ok ? "live" : "error",
      detail: a.detail ?? undefined,
      windows: a.windows,
    },
  };
}
