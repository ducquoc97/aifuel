import { BRAND_SVG } from "@/components/icons/brand-svg";

// Provider icon: a monochrome brand mark (currentColor, follows the
// theme) with a hue-keyed letter monogram fallback for unknown ids.
// Icons ship inline, so the dashboard never fetches third-party assets.

const PROVIDER_HUE: Record<string, string> = {
  anthropic: "#b04a2a", claude: "#b04a2a", antigravity: "#b04a2a",
  openai: "#1d1d1f", codex: "#1d1d1f",
  copilot: "#56349e", github: "#56349e",
  google: "#1a73e8",
  groq: "#d63c23", mistral: "#d9660a", deepseek: "#3d5bf5",
  cohere: "#39594d", openrouter: "#5151d6", together: "#0f6fff",
  fireworks: "#8a2be2", perplexity: "#12808d", xai: "#1d1d1f",
  nvidia: "#5c8f00", huggingface: "#c47c07", cerebras: "#7c3aed",
  deepinfra: "#0e8a5f", moonshot: "#8a5d00", siliconflow: "#0e7490",
  zai: "#b02348", cursor: "#1d1d1f", devin: "#0066cc",
  opencode: "#0e7490", auto: "#1d1d1f", typesafe: "#0e7490",
};

// Provider/vendor ids that share another id's brand mark.
const ICON_ALIAS: Record<string, string> = {
  google: "gemini", gemma: "gemini", "gemini-cli": "gemini",
  siliconflow: "siliconcloud", togetherai: "together", "z-ai": "zai",
  glm: "zhipu", grok: "xai", "x-ai": "xai", "meta-llama": "meta",
  llama: "meta", lm_studio: "lmstudio", "lm-studio": "lmstudio",
  moonshotai: "moonshot", "github-copilot": "copilot",
  "claude-code": "claude", mistralai: "mistral", chatgpt: "openai",
};

// A selector's provider part: "groq:api-key/llama" -> "groq",
// "openai/gpt-5" -> "openai", "codex" -> "codex".
function providerKey(name: string): string {
  return String(name || "").toLowerCase().split(/[:/]/)[0].trim();
}

export function providerHue(name: string): string {
  return PROVIDER_HUE[providerKey(name)] || "#6b6b70";
}

// Bare model ids ("gpt-5", "gemini-2.5-pro", "claude-sonnet-4") carry
// their vendor as a prefix.
const MODEL_PREFIX: [RegExp, string][] = [
  [/^(gpt|o\d|chatgpt|codex)/, "openai"],
  [/^claude/, "claude"],
  [/^gemini|^gemma/, "gemini"],
  [/^(llama|meta-)/, "meta"],
  [/^(kimi)/, "kimi"],
  [/^(glm)/, "zhipu"],
  [/^(qwen|qwq)/, "qwen"],
  [/^(mistral|mixtral|codestral|ministral)/, "mistral"],
  [/^deepseek/, "deepseek"],
  [/^grok/, "xai"],
  [/^minimax/, "minimax"],
];

export function brandIconId(name: string): string | null {
  const key = providerKey(name);
  const id = ICON_ALIAS[key] || key;
  if (BRAND_SVG[id]) return id;
  const bare = String(name || "").toLowerCase().split(":")[0];
  const model = bare.includes("/") ? bare.split("/").slice(1).join("/") : bare;
  for (const [re, icon] of MODEL_PREFIX) if (re.test(model)) return icon;
  return null;
}

// size "tile" (default) draws the rounded tile used in card headers;
// size "inline" draws a bare 16px mark beside text.
export function Monogram({
  name,
  size = "tile",
}: {
  name: string;
  size?: "tile" | "inline";
}) {
  const icon = brandIconId(name);
  const cls = `provider-icon${size === "inline" ? " provider-icon-inline" : ""}`;
  if (icon) {
    return (
      <span className={`${cls} provider-icon-brand`} aria-hidden="true">
        <svg
          viewBox="0 0 24 24"
          fill="currentColor"
          fillRule="evenodd"
          focusable="false"
          dangerouslySetInnerHTML={{ __html: BRAND_SVG[icon] }}
        />
      </span>
    );
  }
  const lead = String(name || "").toLowerCase().match(/[a-z0-9]/);
  return (
    <span
      className={cls}
      style={{ ["--ph" as string]: providerHue(name) }}
      aria-hidden="true"
    >
      {lead ? lead[0].toUpperCase() : "?"}
    </span>
  );
}
