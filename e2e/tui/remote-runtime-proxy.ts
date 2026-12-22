/**
 * A proxy in front of a real runtime that reports another host name from
 * `GET /agents/me`, so a client sees the runtime as one on another machine.
 * Every other request, the chat socket included, passes through unchanged.
 */

import http from 'node:http';
import net from 'node:net';

export const REMOTE_HOST_NAME = 'e2e-remote-host';

export interface RemoteRuntimeProxy {
  /** The proxy's base URL, for `PRISM_HTTP_URL`. */
  url: string;
  close(): Promise<void>;
}

/** Listens on `listenPort`, or on a free port without one. */
export async function startRemoteRuntimeProxy(runtimePort: number, listenPort = 0): Promise<RemoteRuntimeProxy> {
  const sockets = new Set<net.Socket>();
  const server = http.createServer((req, res) => {
    const rewrite = req.method === 'GET' && req.url === '/agents/me';
    const headers = { ...req.headers };
    // The rewritten answer is read as JSON, so it must not come compressed.
    if (rewrite) delete headers['accept-encoding'];
    const upstream = http.request(
      { host: '127.0.0.1', port: runtimePort, method: req.method, path: req.url, headers },
      (answer) => {
        if (!rewrite || answer.statusCode !== 200) {
          res.writeHead(answer.statusCode ?? 502, answer.headers);
          answer.pipe(res);
          return;
        }
        const chunks: Buffer[] = [];
        answer.on('data', (chunk: Buffer) => chunks.push(chunk));
        answer.on('end', () => {
          const me = JSON.parse(Buffer.concat(chunks).toString('utf8'));
          const body = JSON.stringify({ ...me, hostName: REMOTE_HOST_NAME });
          res.writeHead(200, { ...answer.headers, 'content-length': String(Buffer.byteLength(body)) });
          res.end(body);
        });
      },
    );
    upstream.on('error', () => res.destroy());
    req.pipe(upstream);
  });
  server.on('upgrade', (req: http.IncomingMessage, socket: net.Socket, head: Buffer) => {
    const upstream = net.connect(runtimePort, '127.0.0.1', () => {
      const lines = [`${req.method} ${req.url} HTTP/${req.httpVersion}`];
      for (let i = 0; i < req.rawHeaders.length; i += 2) lines.push(`${req.rawHeaders[i]}: ${req.rawHeaders[i + 1]}`);
      upstream.write(`${lines.join('\r\n')}\r\n\r\n`);
      upstream.write(head);
      upstream.pipe(socket);
      socket.pipe(upstream);
    });
    for (const s of [socket, upstream]) {
      sockets.add(s);
      s.on('close', () => sockets.delete(s));
    }
    upstream.on('error', () => socket.destroy());
    socket.on('error', () => upstream.destroy());
  });
  await new Promise<void>((resolve) => server.listen(listenPort, '127.0.0.1', resolve));
  const { port } = server.address() as net.AddressInfo;
  return {
    url: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise<void>((resolve) => {
        for (const s of sockets) s.destroy();
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  };
}
