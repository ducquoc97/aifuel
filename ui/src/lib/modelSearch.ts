// Token search over model ids and labels: "claude 5.2" finds "claude-fable-5.2".
const tokens = (s: string) => s.toLowerCase().split(/[\s\-._/]+/).filter(Boolean);

export function matchesModel(query: string, id: string, label = ""): boolean {
  const want = tokens(query);
  if (!want.length) return true;
  const hay = `${id} ${label}`.toLowerCase().replace(/[\s\-._/]+/g, " ");
  return want.every((t) => hay.includes(t));
}
