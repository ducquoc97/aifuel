import { useEffect, useState } from "react";
import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api, apiGet, apiPost } from "@/lib/api";
import { usePrivacy } from "@/lib/privacy";
import { PROVIDER_TITLE } from "@/lib/accounts";
import { ConfirmDialog } from "./AccountParts";
import { CopyButton } from "./gateway/shared";

// State of one browser sign-in, as /api/accounts/login/{job} reports it.
interface LoginView {
  state: "running" | "done" | "failed";
  url?: string;
  code?: string;
  prompt?: string;
  account?: { label: string; outcome: string };
  error?: string;
}

type Phase =
  | { kind: "starting" }
  | { kind: "error"; message: string }
  | ({ kind: "job"; id: string } & LoginView);

const POLL_MS = 1000;

// "Add" starts the CLI's own login on the server and walks the user through
// the one step it needs. Closing the dialog cancels a login still running.
export function AddAccountDialog({
  provider,
  busy,
  onClose,
  onAdded,
  onSaveCurrent,
}: {
  provider: keyof typeof PROVIDER_TITLE;
  busy: boolean;
  onClose: () => void;
  onAdded: () => void;
  onSaveCurrent: () => void;
}) {
  const [attempt, setAttempt] = useState(0);
  const [phase, setPhase] = useState<Phase>({ kind: "starting" });
  const [code, setCode] = useState("");
  const [sent, setSent] = useState(false);
  const { mask } = usePrivacy();

  useEffect(() => {
    let live = true;
    let job: string | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    setPhase({ kind: "starting" });
    setSent(false);
    setCode("");
    const poll = async (id: string) => {
      try {
        const view = await apiGet<LoginView>(`/api/accounts/login/${id}`);
        if (!live) return;
        setPhase({ kind: "job", id, ...view });
        if (view.state === "running")
          timer = setTimeout(() => poll(id), POLL_MS);
        else {
          job = null;
          if (view.state === "done") onAdded();
        }
      } catch (e) {
        if (live) setPhase({ kind: "error", message: (e as Error).message });
      }
    };
    apiPost<{ job: string }>("/api/accounts/login", { provider })
      .then(({ job: id }) => {
        job = id;
        if (live) poll(id);
        else
          api(`/api/accounts/login/${id}`, { method: "DELETE" }).catch(
            () => {},
          );
      })
      .catch(
        (e: Error) => live && setPhase({ kind: "error", message: e.message }),
      );
    return () => {
      live = false;
      clearTimeout(timer);
      if (job)
        api(`/api/accounts/login/${job}`, { method: "DELETE" }).catch(() => {});
    };
    // onAdded is a stable reload callback; a new attempt restarts the login.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, attempt]);

  const title = `Add a ${PROVIDER_TITLE[provider]} account`;
  const job = phase.kind === "job" ? phase : null;
  const failed = phase.kind === "error" || job?.state === "failed";
  const done = job?.state === "done";

  const sendCode = async () => {
    if (!job || !code.trim()) return;
    setSent(true);
    try {
      await apiPost(`/api/accounts/login/${job.id}/input`, { text: code });
    } catch (e) {
      setSent(false);
      setPhase({ kind: "error", message: (e as Error).message });
    }
  };

  return (
    <ConfirmDialog
      title={title}
      cancelLabel={done ? "Done" : "Cancel"}
      confirmLabel={failed ? "Retry" : undefined}
      onConfirm={() => setAttempt((n) => n + 1)}
      onCancel={onClose}
    >
      <div className="flex flex-col gap-3" aria-live="polite">
        {done && (
          <p className="text-ink">
            Added {mask(job.account?.label ?? "the account")}.
          </p>
        )}
        {failed && (
          <p className="text-err">
            {phase.kind === "error"
              ? phase.message
              : (job?.error ?? "Sign-in failed.")}
          </p>
        )}
        {!done && !failed && (
          <>
            {job?.code ? (
              <>
                <div className="flex items-center gap-3">
                  <span className="font-mono text-2xl font-semibold tracking-[0.12em] text-ink select-all">
                    {job.code}
                  </span>
                  <CopyButton text={job.code} />
                </div>
                {job.url && (
                  <SignInLink
                    url={job.url}
                  >{`Open ${displayUrl(job.url)}`}</SignInLink>
                )}
              </>
            ) : (
              job?.url && (
                <SignInLink url={job.url} primary>
                  Open sign-in page
                </SignInLink>
              )
            )}
            {job?.prompt && !sent && (
              <form
                className="flex gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  sendCode();
                }}
              >
                <Input
                  className="min-w-0 flex-1"
                  value={code}
                  onChange={(e) => setCode(e.target.value)}
                  placeholder="Paste the code from the browser"
                  aria-label="Code from the browser"
                />
                <Button type="submit" disabled={!code.trim()}>
                  Send
                </Button>
              </form>
            )}
            <p className="flex items-center gap-2" role="status">
              <Loader2 className="size-3.5 animate-spin" />
              {job?.url
                ? "Waiting for you to finish signing in…"
                : "Starting sign-in…"}
            </p>
          </>
        )}
        {!done && (
          <button
            className="self-start text-xs text-ink-48 underline-offset-2 hover:text-ink hover:underline disabled:opacity-50"
            disabled={busy}
            onClick={onSaveCurrent}
          >
            Save current login instead
          </button>
        )}
      </div>
    </ConfirmDialog>
  );
}

function displayUrl(url: string) {
  try {
    const u = new URL(url);
    return u.host + u.pathname.replace(/\/$/, "");
  } catch {
    return url;
  }
}

function SignInLink({
  url,
  primary,
  children,
}: {
  url: string;
  primary?: boolean;
  children: string;
}) {
  return primary ? (
    <Button
      variant="primary"
      className="self-start"
      onClick={() => window.open(url, "_blank", "noopener")}
    >
      {children}
    </Button>
  ) : (
    <a
      className="self-start text-ink underline underline-offset-2 hover:text-accent"
      href={url}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children}
    </a>
  );
}
