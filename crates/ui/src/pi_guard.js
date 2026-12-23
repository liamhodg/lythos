// Loaded into Pi by Lythos. Pi has no sandbox, so file tools are held to the deck's folder here,
// and Lythos's own tools are registered. Plain JavaScript, so that it needs no build step.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const FILE_TOOLS = ["read", "edit", "write", "grep", "find", "ls"];

// The real location of a path. Every link is followed, also one whose target does not exist yet,
// since writing through it would create the target.
function real(p, hops = 0) {
  const whole = path.resolve(p);
  let out = path.parse(whole).root;
  for (const part of whole.slice(out.length).split(path.sep).filter(Boolean)) {
    const next = path.join(out, part);
    let link;
    try {
      link = fs.lstatSync(next).isSymbolicLink();
    } catch (e) {
      if (e.code !== "ENOENT") throw e;
      link = false;
    }
    if (link && hops > 40) throw new Error("Too many links.");
    out = link ? real(path.resolve(out, fs.readlinkSync(next)), hops + 1) : next;
  }
  return out;
}

function inside(root, p) {
  const rel = path.relative(real(root), p);
  return rel === "" || (rel !== ".." && !rel.startsWith(".." + path.sep) && !path.isAbsolute(rel));
}

// Pi rewrites a path before it uses it: unusual spaces, a leading "@" and "~".
function asPi(given) {
  let p = given.replace(/[\u00A0\u2000-\u200A\u202F\u205F\u3000]/g, " ");
  if (p.startsWith("@")) p = p.slice(1);
  if (p === "~" || p.startsWith("~/") || p.startsWith("~\\")) p = os.homedir() + p.slice(1);
  return p;
}

// To read a file that is not there, Pi also tries other spellings of its name.
function spelled(p) {
  const nfd = p.normalize("NFD");
  const ampm = p.replace(/ (AM|PM)\./gi, "\u202F$1.");
  const curly = (s) => s.replace(/'/g, "\u2019");
  return [p, ampm, nfd, curly(p), curly(nfd)].find((v) => fs.existsSync(v)) ?? p;
}

export default function (pi) {
  const cfg = JSON.parse(process.env.LYTHOS_GUARD);
  pi.on("tool_call", async (event) => {
    const name = event.toolName;
    if (name.startsWith("mcp__lythos__")) return;
    const no = (reason) => ({ block: true, reason });
    if (!FILE_TOOLS.includes(name)) return no("Lythos does not allow this tool.");
    const input = event.input ?? {};
    const given = input.path ?? ".";
    if (typeof given !== "string") return no("Give a plain path.");
    const plain = asPi(given);
    if (plain.startsWith("file:")) return no("Give a plain path.");
    for (const glob of [name === "find" ? input.pattern : undefined, input.glob]) {
      if (typeof glob === "string" && (glob.includes("..") || glob.startsWith("/") || glob.startsWith("~"))) {
        return no("A pattern stays inside the folder it searches.");
      }
    }
    let target = path.resolve(cfg.write, plain);
    if (name === "read") target = spelled(target);
    target = real(target);
    const writing = name === "edit" || name === "write";
    const roots = writing ? [cfg.write] : [cfg.write, ...cfg.read];
    const allowed = (p) => roots.some((root) => inside(root, p));
    // Pi gets the path that was checked, and rewrites it once more.
    if (!allowed(target) || !allowed(real(asPi(target)))) return no("That is outside the deck's folder.");
    event.input.path = target;
  });
  if (cfg.url) {
    pi.registerMcpServer("lythos", {
      url: cfg.url,
      headers: { Authorization: `Bearer ${process.env.LYTHOS_MCP_TOKEN}` },
      exposure: "direct",
    });
  }
  fs.writeFileSync(cfg.ready, "");
}
