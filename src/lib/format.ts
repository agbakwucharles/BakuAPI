export function bytes(n: number): string {
  if (n < 1000) return `${n} B`;
  const units = ["kB", "MB", "GB", "TB"];
  let v = n;
  let u = -1;
  do {
    v /= 1000;
    u++;
  } while (v >= 999.5 && u < units.length - 1);
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]!}`;
}
export function duration(ms: number): string {
  if (ms === 0) return "0 ms";
  if (ms < 1) return `${ms.toFixed(2)} ms`;
  if (ms < 10) return `${ms.toFixed(1)} ms`;
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 2 : 1)} s`;
  const s = Math.round(ms / 1000);
  return s % 60 ? `${Math.floor(s / 60)} min ${s % 60} s` : `${s / 60} min`;
}
export const clock = (at: string | number) => new Date(at).toLocaleTimeString([], { hour12: false });
export const preciseClock = (at: string) => {
  const d = new Date(at);
  return `${d.toLocaleTimeString([], { hour12: false })}.${String(d.getMilliseconds()).padStart(3, "0")}`;
};
export function when(at: string): string {
  const d = new Date(at);
  return d.toDateString() === new Date().toDateString() ? clock(at) : d.toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
}
export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
export const statusTone = (s: number) => (s >= 400 ? "text-bad" : s >= 300 ? "text-warn" : "text-ok");
export const methodTone = (m: string) => ({ GET: "text-ok", HEAD: "text-ok", OPTIONS: "text-muted", POST: "text-warn", PUT: "text-info", PATCH: "text-info", DELETE: "text-bad" })[m.toUpperCase()] ?? "text-muted";
