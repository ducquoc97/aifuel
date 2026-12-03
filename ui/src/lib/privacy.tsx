import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";

// Privacy mode hides identities (emails, account ids/labels, logins) but never usage numbers.
// The flag is read synchronously in the initial state, so a reload never paints unmasked data.
const KEY = "aifuel.privacy.hidden";

const readHidden = () => {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
};

const dots = (s: string) => (s ? `${s[0]}•••` : "•••");

// quoc@emotiv.com -> q•••@e•••.com ; anything else -> first char + •••
export function maskValue(s: string): string {
  const at = s.lastIndexOf("@");
  if (at < 1) return dots(s);
  const domain = s.slice(at + 1);
  const dot = domain.lastIndexOf(".");
  const host = dot > 0 ? domain.slice(0, dot) : domain;
  return `${dots(s.slice(0, at))}@${dots(host)}${dot > 0 ? domain.slice(dot) : ""}`;
}

interface Privacy {
  hidden: boolean;
  toggle: () => void;
  // Masks only while privacy mode is on.
  mask: (s: string) => string;
}

const Ctx = createContext<Privacy>({ hidden: false, toggle: () => {}, mask: (s) => s });
export const usePrivacy = () => useContext(Ctx);

export function PrivacyProvider({ children }: { children: ReactNode }) {
  const [hidden, setHidden] = useState(readHidden);
  const toggle = useCallback(
    () =>
      setHidden((h) => {
        try {
          localStorage.setItem(KEY, h ? "0" : "1");
        } catch {
          /* private mode: the toggle still works for this session */
        }
        return !h;
      }),
    [],
  );
  const value = useMemo<Privacy>(
    () => ({ hidden, toggle, mask: hidden ? maskValue : (s) => s }),
    [hidden, toggle],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
