import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { defineMd3Config } from "@vaam-apps/vitepress-md3/config";
import { withMermaid } from "vitepress-plugin-mermaid";
// The `::: in-depth` container of STRUCTURE.md v3: a closed <details> for the part of a page a reader may skip.
import { inDepth } from "./theme/in-depth";
// The one slug function of the sources' checker (tools/docs-check) and of this site, so the two cannot drift.
import { githubSlug } from "../../tools/docs-check/slug.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// The sidebar entries of a folder, titled by each page's first heading. With `only`, just those pages in that order;
// otherwise every page, less `skip`.
function pages(dir: string, skip: string[] = [], only?: string[]) {
  const files = only ?? readdirSync(join(root, dir)).filter((f) => f.endsWith(".md") && f !== "README.md" && !skip.includes(f)).sort();
  return files.map((f) => {
    const text = readFileSync(join(root, dir, f), "utf8").match(/^# (.+)$/m)?.[1];
    const base = f.replace(/\.md$/, "");
    const item: { text: string; link: string; collapsed?: boolean; items?: unknown[] } = {
      text: (text ?? base).replace(/`/g, ""),
      link: `/${dir}/${base}`,
    };
    // A long page is a short index with its parts in a folder of its name: they hang under it.
    if (existsSync(join(root, dir, base))) {
      const parts = pages(`${dir}/${base}`);
      if (parts.length) Object.assign(item, { collapsed: true, items: parts.map((p) => ({ ...p, text: p.text.replace(/^[^:]+: /, "") })) });
    }
    return item;
  });
}

// The pages of reference/, each long page as a collapsed group: its index page, then the parts in its same-named folder.
function referencePages() {
  const dir = "reference";
  return pages(dir).map((item) => {
    const stem = item.link.split("/").pop() as string;
    if (stem === "environment") {
      const first = pages(`${dir}/environment`, [], readdirSync(join(root, `${dir}/environment`)).filter((f) => f.startsWith("00-")).sort());
      return { text: item.text, link: item.link, collapsed: true, items: first };
    }
    try {
      const parts = pages(`${dir}/${stem}`);
      return { text: item.text, link: item.link, collapsed: true, items: parts };
    } catch {
      return item;
    }
  });
}

// reference/environment/: each page `NN-name.md` is an index, its parts are `NN-name-PP.md`.
function environmentPages() {
  const dir = "reference/environment";
  const files = readdirSync(join(root, dir)).filter((f) => f.endsWith(".md") && !f.startsWith("00-")).sort();
  const parts = (stem: string) => files.filter((f) => f.startsWith(`${stem}-`) && /-\d\d\.md$/.test(f));
  return files
    .filter((f) => !/-\d\d\.md$/.test(f))
    .map((f) => {
      const [item] = pages(dir, [], [f]);
      return { ...item, collapsed: true, items: pages(dir, [], parts(f.replace(/\.md$/, ""))) };
    });
}

// The shared section structure: see STRUCTURE.md. The system's and the platform's sites use the same one.
const sidebar = [
  {
    text: "Overview",
    items: [
      { text: "adam-rs", link: "/" },
      { text: "Roadmap", link: "https://github.com/vymalo/another-adam-rs/blob/main/ROADMAP.md" },
      { text: "Roadmap pages", collapsed: true, items: pages("roadmap").map((p) => ({ ...p, text: p.text.replace(/^[^:]+: /, "") })) },
      { text: "From the README", collapsed: true, items: pages("overview", ["learn.md", "guides.md", "guides-more.md", "reference-contracts.md", "reference-behaviour.md", "contribute.md"]) },
    ],
  },
  {
    text: "Get started",
    items: [
      { text: "First success", link: "/tutorials/getting-started" },
      ...pages("tutorials", [], ["try-the-agents.md"]),
      ...pages("how-to", [], ["run-locally.md"]),
    ],
  },
  {
    text: "Guides",
    collapsed: true,
    items: [
      { text: "Use", items: pages("how-to", [], ["write-an-agent.md"]) },
      { text: "Deploy", items: pages("how-to", [], ["deploy-the-coder.md", "back-up-the-coder-database.md", "releases.md"]) },
      {
        text: "Operate",
        items: pages("how-to", [], [
          "upgrade-an-adam-deployment.md",
          "egress-and-run-pod-network.md",
          "turn-on-the-cpu-guard.md",
          "read-a-stuck-run.md",
          "troubleshoot-by-error-class.md",
          "export-runs-for-training.md",
        ]),
      },
      { text: "Extend", items: pages("how-to", [], ["embed-adam.md", "embed-in-an-app.md", "embed-a-local-agent.md", "embed-with-mcp-servers.md"]) },
    ],
  },
  {
    text: "Reference",
    collapsed: true,
    items: [
      ...pages("api"),
      // rustdoc of the library crates, built by the docs-site workflow into /rust/ (not a VitePress page);
      // target "_self" makes it a full page load, since the client router skips links with a target.
      { text: "Rust API", link: "/rust/adam/index.html", target: "_self" },
      ...referencePages(),
      { text: "Environment variables, by part", collapsed: true, items: environmentPages() },
    ],
  },
  {
    text: "Architecture",
    items: [
      ...pages("explanation", [], ["concepts.md", "how-a-release-happens.md"]),
      { text: "Architecture", link: "/architecture/" },
      ...pages("architecture"),
      // The parts of the split sections, each under its index page.
      { text: "Building blocks, by part", collapsed: true, items: pages("architecture/building-blocks") },
      { text: "Runtime view, by part", collapsed: true, items: pages("architecture/runtime") },
      { text: "Deployment view, by part", collapsed: true, items: pages("architecture/deployment") },
      { text: "Cross-cutting concepts, by part", collapsed: true, items: pages("architecture/crosscutting") },
      { text: "Decisions, by topic", collapsed: true, items: pages("architecture/decisions") },
      { text: "Glossary, by part", collapsed: true, items: pages("architecture/glossary") },
    ],
  },
  {
    text: "Contributing",
    items: [
      ...pages("how-to", [], ["contribute.md", "testing.md", "write-these-docs.md", "install-the-adam-skills.md"]),
    ],
  },
];

// A how-to page that no group lists would be missing from the sidebar without a word: fail the build instead.
{
  const grouped = new Set(JSON.stringify(sidebar).match(/\/how-to\/[\w-]+/g));
  const missing = readdirSync(join(root, "how-to"))
    .filter((f) => f.endsWith(".md") && f !== "README.md")
    .filter((f) => !grouped.has(`/how-to/${f.replace(/\.md$/, "")}`));
  if (missing.length) throw new Error(`docs/how-to: not in the sidebar (add to a group in .vitepress/config.ts): ${missing.join(", ")}`);
}

// Prose writes <agent> or <ThreadShare> meaning a placeholder; Vue would read it as a component and fail the build.
// Only real HTML elements pass through, everything else is shown as the text it is.
// The API page (api/a2a-server.md) also uses `script` and the components of vitepress-openapi: allowed there, nowhere else.
const API_ONLY = ["script", "oaspec", "oaoperation"];
const isApiPage = (relativePath = "") => /^api\/[\w-]+\.md$/.test(relativePath);
const HTML = new Set(
  "a abbr blockquote br code details dd div dl dt em figcaption figure h1 h2 h3 h4 h5 h6 hr i img kbd li ol p picture pre small source span strong sub summary sup table tbody td tfoot th thead tr u ul video".split(" "),
);
export function escapeUnknownTags(md: any) {
  // `{{` is a Vue expression to the compiler; the docs mean the characters.
  const render = md.render.bind(md);
  md.render = (src: string, env: unknown) => render(src, env).replace(/\{\{/g, "&#123;&#123;");
  for (const rule of ["html_inline", "html_block"]) {
    const original = md.renderer.rules[rule];
    md.renderer.rules[rule] = (tokens: any, i: number, ...rest: any[]) => {
      const env = rest[1] as { relativePath?: string } | undefined;
      const content: string = tokens[i].content;
      const tags = [...content.matchAll(/<\/?([A-Za-z][\w-]*)/g)].map((m) => m[1].toLowerCase());
      const wellFormed = /^\s*(<\/?[A-Za-z][\w-]*(\s+[\w:-]+(="[^"]*")?)*\s*\/?>\s*)+$/.test(content) || tokens[i].type === "html_block";
      if (wellFormed && tags.every((t) => HTML.has(t) || (API_ONLY.includes(t) && isApiPage(env?.relativePath)))) return original(tokens, i, ...rest);
      return md.utils.escapeHtml(content).replace(/\{\{/g, "&#123;&#123;");
    };
  }
}

const REPO = "https://github.com/vymalo/another-adam-rs";
// The folders' README.md files that `rewrites` below serves as index pages.
const INDEX_PAGES = new Set(["README.md", "architecture/README.md"]);

// A relative link out of docs/, or to a file in docs/ that is not a page (json, yaml, images), is the file on GitHub;
// a link to a README.md that the site serves as an index lands on that index.
function leavingDocsLinks(state: any) {
  const from = posix.dirname(state.env?.relativePath ?? "index.md");
  for (const block of state.tokens)
    for (const t of block.children ?? [])
      if (t.type === "link_open") {
        const href: string | null = t.attrGet("href");
        if (!href || href.startsWith("#") || href.startsWith("/") || /^[a-z][a-z0-9+.-]*:/i.test(href)) continue;
        const [, path, rest = ""] = href.match(/^([^#?]*)(.*)$/)!;
        const resolved = posix.normalize(posix.join(from, decodeURI(path)));
        // The rustdoc is copied in after the build; it is a site page, never a GitHub file.
        if (/^(\.\.\/)*rust\//.test(path)) continue;
        const outside = resolved === ".." || resolved.startsWith("../");
        const ext = posix.extname(resolved);
        if (outside || (ext !== "" && ext !== ".md")) {
          const repoPath = outside ? posix.normalize(posix.join("docs", resolved)) : `docs/${resolved}`;
          const dir = path.endsWith("/") || ext === "";
          t.attrSet("href", `${REPO}/${dir ? "tree" : "blob"}/main/${repoPath.replace(/\/$/, "")}${rest}`);
        } else if (INDEX_PAGES.has(resolved)) {
          t.attrSet("href", href.replace(/README\.md(?=#|$)/, "index.md"));
        }
      }
}

export default withMermaid(
  defineMd3Config({
    title: "adam-rs",
    description: "A Rust framework for durable AI agents.",
    base: process.env.DOCS_BASE ?? "/another-adam-rs/",
    cleanUrls: true,
    rewrites: { "README.md": "index.md", "architecture/README.md": "architecture/index.md" },
    // Links that leave docs/ (crate READMEs, deploy/, .agents/, ...) are rewritten to GitHub below, so every dead link
    // left fails the build. /rust/ is the rustdoc the workflow copies in after this build, so it does not exist yet
    // while links are checked; docs/.vitepress/check-links.mjs skips it for the same reason.
    ignoreDeadLinks: [/^(\/|(\.\.\/)*)rust\//],
    srcExclude: ["**/node_modules/**"],
    themeConfig: {
      md3: { style: "expressive", seed: "#c6f21a" },
      nav: [
        { text: "Overview", link: "/" },
        { text: "Get started", link: "/tutorials/getting-started" },
        { text: "Reference", link: "/reference/a2a-server" },
        { text: "Architecture", link: "/architecture/" },
      ],
      sidebar,
      outline: { level: [2, 3] },
      search: { provider: "local" },
      editLink: { pattern: "https://github.com/vymalo/another-adam-rs/edit/main/docs/:path" },
    },
    markdown: {
      // GitHub's heading ids, so a `#59a-...` or em-dash anchor written for GitHub lands here too: VitePress would
      // prefix `_` to an id that starts with a digit and keep the em dash. Repeats get -1, -2 from the anchor plugin.
      anchor: { slugify: githubSlug },
      config: (md: any) => {
        escapeUnknownTags(md);
        md.core.ruler.push("links-leaving-docs", leavingDocsLinks);
        md.use(inDepth);
      },
    },
  }),
);
