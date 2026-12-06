/**
 * An OTLP/HTTP logs receiver for the product telemetry a runtime under test
 * exports, and the events it has received.
 */

import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

interface OtlpAttribute {
  key: string;
  value?: { stringValue?: string };
}

interface OtlpLogsRequest {
  resourceLogs?: {
    resource?: { attributes?: OtlpAttribute[] };
    scopeLogs?: { logRecords?: { eventName?: string; attributes?: OtlpAttribute[] }[] }[];
  }[];
}

/** An OTLP/HTTP logs receiver that keeps every request body it is sent. */
export interface Collector {
  url: string;
  requests: OtlpLogsRequest[];
  close(): Promise<void>;
}

export async function startCollector(): Promise<Collector> {
  const requests: OtlpLogsRequest[] = [];
  const server: Server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => chunks.push(chunk));
    req.on('end', () => {
      if (req.url === '/v1/logs') requests.push(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end('{}');
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    close: () => new Promise((resolve) => server.close(() => resolve())),
  };
}

function flatten(attributes: OtlpAttribute[] | undefined): Record<string, string> {
  return Object.fromEntries((attributes ?? []).map((a) => [a.key, a.value?.stringValue ?? '']));
}

/** One received record of an event: its attributes and its batch's resource, as flat maps. */
export interface ReceivedEvent {
  attributes: Record<string, string>;
  resource: Record<string, string>;
}

/** Every record of the event received so far, in the order received. */
export function receivedEvents(collector: Collector, eventName: string): ReceivedEvent[] {
  const found: ReceivedEvent[] = [];
  for (const request of collector.requests) {
    for (const resourceLog of request.resourceLogs ?? []) {
      const resource = flatten(resourceLog.resource?.attributes);
      for (const record of (resourceLog.scopeLogs ?? []).flatMap((s) => s.logRecords ?? [])) {
        if (record.eventName === eventName) found.push({ attributes: flatten(record.attributes), resource });
      }
    }
  }
  return found;
}

/** Wait until `count` records of the event have arrived, and return them all. */
export async function waitForEvents(
  collector: Collector,
  eventName: string,
  count: number,
  timeoutMs: number,
): Promise<ReceivedEvent[]> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const found = receivedEvents(collector, eventName);
    if (found.length >= count) return found;
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Telemetry event "${eventName}" not received ${count} time(s) within ${timeoutMs}ms`);
}
