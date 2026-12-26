// Fails if a package that ships in the app has a known vulnerability, according to https://osv.dev.
// Only names and versions of public packages are sent.
//   node scripts/advisories.mjs
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

/** Advisories that were looked at and do not affect BakuAPI, with the reason. */
const ACCEPTED = {
  "GHSA-hrxw-jjj6-2g2j": "DOMPurify in Monaco: needs SAFE_FOR_TEMPLATES, which Monaco does not use",
  "GHSA-qm7q-q8h9-jg8q": "DOMPurify in Monaco: needs SAFE_FOR_TEMPLATES, which Monaco does not use",
};

const shipped = new Map();
const visit = (name, from) => {
  let dir = from;
  while (!existsSync(join(dir, "node_modules", name, "package.json"))) {
    if (dirname(dir) === dir) return;
    dir = dirname(dir);
  }
  const path = join(dir, "node_modules", name);
  if (shipped.has(path)) return;
  const p = JSON.parse(readFileSync(join(path, "package.json"), "utf8"));
  shipped.set(path, { name: p.name, version: p.version });
  for (const d of Object.keys(p.dependencies ?? {})) visit(d, path);
};
for (const d of Object.keys(JSON.parse(readFileSync("package.json", "utf8")).dependencies)) visit(d, process.cwd());

const packages = [...shipped.values()];
const body = JSON.stringify({ queries: packages.map(({ name, version }) => ({ package: { ecosystem: "npm", name }, version })) });
const response = await fetch("https://api.osv.dev/v1/querybatch", { method: "POST", body });
if (!response.ok) throw new Error(`osv.dev answered with ${response.status}`);
const { results } = await response.json();
let open = 0;
results.forEach((r, i) => {
  for (const { id } of r.vulns ?? []) {
    if (!ACCEPTED[id]) open++;
    console.log(`${ACCEPTED[id] ? "accepted" : "OPEN    "}  ${packages[i].name} ${packages[i].version}  https://osv.dev/${id}${ACCEPTED[id] ? `  (${ACCEPTED[id]})` : ""}`);
  }
});
console.log(`${packages.length} packages checked, ${open} open advisories`);
process.exit(open ? 1 : 0);
