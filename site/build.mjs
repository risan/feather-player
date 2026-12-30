// Puts the styles and the scripts into the homepage, and the result into `dist`. During a deploy, some
// servers still have the old files: a page that asks for them one by one can get a mix that does not work.
import { createHash } from "node:crypto";
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { buildSync } from "esbuild";

process.chdir(import.meta.dirname);
rmSync("dist", { recursive: true, force: true });
cpSync("public", "dist", { recursive: true });

// The security policy allows exactly these texts, and a browser reads every line end as \n.
const read = (name) => readFileSync(`public/${name}`, "utf8").replace(/\r\n?/g, "\n");
const hash = (text, form) => createHash("sha256").update(text).digest(form);
const allow = (text) => `'sha256-${hash(text, "base64")}'`;
const swap = (text, from, to) => {
  if (!text.includes(from)) {
    throw new Error(`Not found: ${from}`);
  }

  return text.replace(from, () => to);
};

let page = read("index.html");
const css = read("site.css");
page = swap(page, '<link rel="stylesheet" href="/site.css">', `<style>${css}</style>`);

// The laptop is large, so it stays a file that comes later. Its name changes with it: a server with the old
// files says that there is none, and the page keeps its flat scene.
const [{ text: laptop }] = buildSync({
  entryPoints: ["laptop.js"], bundle: true, minify: true, format: "esm", target: "es2022", write: false,
  legalComments: "none", banner: { js: `/*!\nthree.js\n${readFileSync("node_modules/three/LICENSE", "utf8")}*/` },
}).outputFiles;
const laptopName = `/laptop-${hash(laptop, "hex").slice(0, 10)}.js`;
writeFileSync(`dist${laptopName}`, laptop);

const scripts = [];
page = page.replace(/<script src="\/(.+?)" defer><\/script>\n/g, (_, name) => {
  scripts.push(name === "page.js" ? swap(read(name), '"/laptop.js"', `"${laptopName}"`) : read(name));
  return "";
});
page = swap(page, "</body>", `${scripts.map((text) => `<script>${text}</script>\n`).join("")}</body>`);

if (/<script[^>]*\ssrc\s*=|<link[^>]*stylesheet/i.test(page)) {
  throw new Error("The page still asks for a script or a stylesheet.");
}

let headers = read("_headers");
headers = swap(headers, "style-src 'self'", `style-src 'self' ${allow(css)}`);
headers = swap(headers, "script-src 'self'", `script-src 'self' ${scripts.map(allow).join(" ")}`);

writeFileSync("dist/index.html", page);
writeFileSync("dist/_headers", headers);
