// Search over model ids and labels: every space-separated word must appear,
// and "." "_" "-" "/" are interchangeable, so "claude 5.2" finds both
// "claude-fable-5.2" and "claude-fable-5-2".
const norm = (s: string) => s.toLowerCase().replace(/[\s\-._/]+/g, "-");

export function matchesModel(query: string, id: string, label = ""): boolean {
  const words = query.toLowerCase().split(/\s+/).map(norm).filter(Boolean);
  const hay = `${norm(id)} ${norm(label)}`;
  return words.every((w) => hay.includes(w));
}
