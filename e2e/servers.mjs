// Throwaway servers on loopback: HTTP, GraphQL, SSE, WebSocket and gRPC.
import { buildSchema, graphql } from "graphql";
import { createHash } from "node:crypto";
import http from "node:http";
import http2 from "node:http2";

const listen = (s) => new Promise((ok) => s.listen(0, "127.0.0.1", () => ok(s.address().port)));
const read = async (r) => {
  const b = [];
  for await (const c of r) b.push(c);
  return Buffer.concat(b);
};
const schema = buildSchema(`
  type Query { "Finds a book" book(id: ID!): Book books: [Book!]! }
  type Mutation { rename(id: ID!, title: String!): Book }
  type Book { id: ID! title: String! author: Author! }
  type Author { name: String! }
`);
const books = [
  { id: "1", title: "Dune", author: { name: "Frank Herbert" } },
  { id: "2", title: "Solaris", author: { name: "Stanisław Lem" } },
];
const root = { book: ({ id }) => books.find((b) => b.id === id), books, rename: ({ id, title }) => Object.assign({}, books.find((b) => b.id === id), { title }) };
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mP8z8BQz0AEYBxVSF+FABJADveWkH6oAAAAAElFTkSuQmCC", "base64");

function frame(op, data) {
  const head = data.length < 126 ? Buffer.from([0x80 | op, data.length]) : Buffer.from([0x80 | op, 126, data.length >> 8, data.length & 255]);
  return Buffer.concat([head, data]);
}
/** Echoes text and binary messages. */
function socket(req, s) {
  const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
  s.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  s.write(frame(1, Buffer.from('{"hello":"client"}')));
  let buf = Buffer.alloc(0);
  s.on("error", () => s.destroy());
  s.on("data", (d) => {
    buf = Buffer.concat([buf, d]);
    while (buf.length >= 6) {
      const op = buf[0] & 15;
      let [len, at] = [buf[1] & 127, 2];
      if (len === 126) [len, at] = [buf.readUInt16BE(2), 4];
      if (buf.length < at + 4 + len) return;
      const mask = buf.subarray(at, at + 4);
      const data = Buffer.from(buf.subarray(at + 4, at + 4 + len)).map((b, i) => b ^ mask[i % 4]);
      buf = buf.subarray(at + 4 + len);
      if (op === 8) return s.end(frame(8, data));
      if (op === 9) s.write(frame(10, data));
      if (op === 1 || op === 2) s.write(frame(op, op === 1 ? Buffer.from(`echo: ${data}`) : data));
    }
  });
}

export async function start() {
  /** What the server received */
  const seen = [];
  const web = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    const body = await read(req);
    seen.push({ method: req.method, path: url.pathname, query: url.search, headers: req.headers, body: body.toString() });
    const json = (v, status = 200, headers = {}) => res.writeHead(status, { "content-type": "application/json", ...headers }).end(JSON.stringify(v));
    switch (url.pathname) {
      case "/items":
        return json({ page: Number(url.searchParams.get("page") ?? 1), big: 1, items: Array.from({ length: 5 }, (_, i) => ({ id: i + 1, name: `Item ${i + 1}`, price: 9.5 * (i + 1), tags: ["a", "b"], stock: i % 2 ? null : 4 })) }, 200, { "set-cookie": "visit=42; Path=/; HttpOnly", "access-control-allow-origin": "https://shop.example" });
      case "/big":
        return res.writeHead(200, { "content-type": "application/json" }).end('{"id":12345678901234567890}');
      case "/echo":
        return json({ method: req.method, headers: req.headers, body: body.toString() });
      case "/page":
        return res.writeHead(200, { "content-type": "text/html" }).end("<h1>Preview works</h1><p id=t>static</p><script>document.getElementById('t').textContent='script ran';parent.postMessage('escaped','*')</script>");
      case "/feed.xml":
        return res.writeHead(200, { "content-type": "application/xml" }).end('<?xml version="1.0"?><feed><entry id="1"><title>One</title></entry></feed>');
      case "/pixel.png":
        return res.writeHead(200, { "content-type": "image/png" }).end(PNG);
      case "/slow":
        return void setTimeout(() => json({ late: true }), 30_000).unref();
      case "/graphql": {
        const { query, variables, operationName } = JSON.parse(body);
        return json(await graphql({ schema, source: query, rootValue: root, variableValues: variables, operationName }));
      }
      case "/events": {
        res.writeHead(200, { "content-type": "text/event-stream" });
        let n = 0;
        const t = setInterval(() => res.write(`id: ${++n}\nevent: tick\ndata: {"n":${n}}\n\n`), 60);
        return void res.on("close", () => clearInterval(t));
      }
      default:
        return json({ error: "not found" }, 404);
    }
  });
  web.on("upgrade", (req, s) => socket(req, s));

  // Just enough gRPC: message Hello { string name = 1; } in both directions.
  const grpc = http2.createServer();
  grpc.on("stream", async (s, h) => {
    const body = await read(s);
    const name = body.subarray(7, 7 + body[6]).toString();
    seen.push({ method: "GRPC", path: h[":path"], body: name });
    const text = Buffer.from(`Hello ${name}`);
    const message = Buffer.concat([Buffer.from([10, text.length]), text]);
    s.respond({ ":status": 200, "content-type": "application/grpc" }, { waitForTrailers: true });
    s.on("wantTrailers", () => s.sendTrailers({ "grpc-status": "0" }));
    s.end(Buffer.concat([Buffer.from([0, 0, 0, 0, message.length]), message]));
  });
  return { seen, base: `http://127.0.0.1:${await listen(web)}`, grpc: `http://127.0.0.1:${await listen(grpc)}` };
}
