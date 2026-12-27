// Serves app/ui with fake data injected, for working on the UI without Rust.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";

const here = import.meta.dirname;
const types = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".svg": "image/svg+xml", ".woff2": "font/woff2" };

createServer(async (req, res) => {
  const path = normalize(new URL(req.url, "http://x").pathname);
  const file = path.startsWith("/dev/") ? join(here, path.slice(5)) : join(here, "../ui", path === "/" ? "index.html" : path);
  try {
    let body = await readFile(file);
    if (path === "/") body = String(body).replace('<script type="module" src="app.js">', '<script type="module" src="/dev/mock.js"></script>\n$&');
    res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
}).listen(5199, "127.0.0.1", () => console.log("http://localhost:5199/?as=pc"));
