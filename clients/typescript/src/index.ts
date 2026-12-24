/**
 * Typed client for the RackCite API.
 *
 * Free endpoints: catalog, preview, fixing, fixingHistory, liveFeed, replay, mcp.
 * Paid endpoint: quoteChallenge() calls GET /api/quote without a payment header
 * and parses the HTTP 402 x402 challenge. Paying is intentionally out of scope
 * for this dependency-free client: pass the challenge to an x402 client of
 * your choice, then retry GET /api/quote with a PAYMENT-SIGNATURE header.
 */

export interface RackCiteClientOptions {
  /** Base URL, default https://rackcite.sieralabs.com */
  baseUrl?: string;
  /** Optional account API key (rc_live_...) sent as X-API-Key. Never bypasses x402 payment. */
  apiKey?: string;
  /** Optional fetch implementation (defaults to global fetch). */
  fetch?: typeof fetch;
}

export interface GpuVariantInfo {
  variant: string;
  memoryGb: number;
  liveProviders: string[];
  curatedProviders: string[];
}

export interface CatalogGpu {
  gpu: string;
  variants: GpuVariantInfo[];
}

export interface CatalogResponse {
  gpus: CatalogGpu[];
  count: number;
  variantCount: number;
  notes: string;
}

export interface PreviewQuote {
  provider: string | null;
  pricePerHourUsd: number | null;
  totalUsd: number | null;
  checkedAt: string | null;
  sourceType: string | null;
  comparable: boolean;
}

export interface PreviewVerdict {
  cheapestProvider: string | null;
  pricePerHourUsd: number | null;
  totalUsd: number | null;
  savingsVsMostExpensiveUsd: number | null;
  quoteCount: number;
  rejectedCount: number;
  checkedAt: string | null;
  sourceType: string | null;
}

export interface PreviewResponse {
  limited: true;
  redacted: false;
  gpu: string;
  variant: string;
  hours: number;
  billing: string;
  generatedAt: string | null;
  verdict: PreviewVerdict;
  cheapestProvider: string | null;
  savingsVsMostExpensiveUsd: number | null;
  quotes: PreviewQuote[];
  locked: string[];
  notes: string[];
}

export interface FixingRow {
  gpu: string;
  variant: string;
  provider: string;
  pricePerHourUsd: number;
  total168h: number;
  checkedAt: string;
}

export interface FixingEntry {
  id: string;
  recordedAt: string;
  rows: FixingRow[];
  prevHash: string;
  hash: string;
}

export interface FixingResponse {
  latest: FixingEntry | null;
  chainValid: boolean;
  count: number;
  historyBeginsAt: string | null;
  intervalSecs: number;
  hashAlgorithm: string;
  note: string;
}

export interface FixingHistoryResponse {
  fixings: FixingEntry[];
  count: number;
  totalEntries: number;
  chainValid: boolean;
  historyBeginsAt: string | null;
}

export interface TickerRow {
  gpu: string;
  variant: string;
  provider: string | null;
  pricePerHourUsd: number | null;
  total168h: number | null;
  checkedAt: string | null;
  deltaVsPrevFixingPct: number | null;
}

export interface ActivityEvent {
  kind: string;
  gpu: string | null;
  variant: string | null;
  at: string;
  source?: string;
}

export interface LiveFeedResponse {
  generatedAt: string;
  pollIntervalSecs: number;
  ticker: TickerRow[];
  counters: {
    catalogModels: number;
    catalogVariants: number;
    comparableQuotes: number;
    providers: number;
    rejected: number;
  };
  activity: ActivityEvent[];
  fixing: {
    id: string;
    recordedAt: string;
    hash: string;
    prevHash: string;
    rowCount: number;
    entryCount: number;
    chainValid: boolean;
  } | null;
  fixingAvailable: boolean;
  fixingError: string | null;
  fixingSparkline: {
    gpu: string;
    variant: string;
    points: { recordedAt: string; pricePerHourUsd: number }[];
    historyBeginsAt: string | null;
  };
  notes: string[];
}

export interface QuoteParams {
  gpu?: string;
  variant?: string;
  hours?: number;
  billing?: "on-demand";
}

/** Parsed x402 v2 exact payment challenge returned by an unpaid GET /api/quote. */
export interface QuoteChallenge {
  status: 402;
  x402Version: number;
  error?: string;
  resource: unknown;
  accepts: unknown[];
  /** Raw PAYMENT-REQUIRED header value (base64-encoded challenge), when present. */
  paymentRequiredHeader: string | null;
  /** Decoded PAYMENT-REQUIRED header JSON, when present. */
  paymentRequired: unknown | null;
}

export interface McpResponse<T = unknown> {
  jsonrpc: "2.0";
  id: number | string | null;
  result?: T;
  error?: { code: number; message: string };
}

export class RackCiteError extends Error {
  readonly status: number;
  readonly body: unknown;
  constructor(message: string, status: number, body: unknown) {
    super(message);
    this.name = "RackCiteError";
    this.status = status;
    this.body = body;
  }
}

function decodeBase64Json(value: string): unknown | null {
  try {
    const g = globalThis as unknown as {
      atob?: (s: string) => string;
      Buffer?: { from: (s: string, enc: string) => { toString: (enc: string) => string } };
    };
    let text: string;
    if (typeof g.atob === "function") {
      text = g.atob(value);
    } else if (g.Buffer) {
      text = g.Buffer.from(value, "base64").toString("utf8");
    } else {
      return null;
    }
    return JSON.parse(text);
  } catch {
    return null;
  }
}

export class RackCiteClient {
  private readonly baseUrl: string;
  private readonly apiKey?: string;
  private readonly fetchImpl: typeof fetch;

  constructor(options: RackCiteClientOptions = {}) {
    this.baseUrl = (options.baseUrl ?? "https://rackcite.sieralabs.com").replace(/\/+$/, "");
    this.apiKey = options.apiKey;
    this.fetchImpl = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  private headers(extra?: Record<string, string>): Record<string, string> {
    const headers: Record<string, string> = { Accept: "application/json", ...extra };
    if (this.apiKey) headers["X-API-Key"] = this.apiKey;
    return headers;
  }

  private async request<T>(path: string, init?: RequestInit): Promise<T> {
    const resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
      ...init,
      headers: this.headers(init?.headers as Record<string, string> | undefined),
    });
    const text = await resp.text();
    let body: unknown = null;
    try {
      body = text ? JSON.parse(text) : null;
    } catch {
      body = text;
    }
    if (!resp.ok) {
      const message =
        body && typeof body === "object" && "message" in body
          ? String((body as { message: unknown }).message)
          : `RackCite request failed with HTTP ${resp.status}`;
      throw new RackCiteError(message, resp.status, body);
    }
    return body as T;
  }

  private query(params: Record<string, string | number | undefined>): string {
    const search = new URLSearchParams();
    for (const [key, value] of Object.entries(params)) {
      if (value !== undefined && value !== "") search.set(key, String(value));
    }
    const qs = search.toString();
    return qs ? `?${qs}` : "";
  }

  /** GET /api/catalog — full catalog (39 models / 50 variants). */
  catalog(): Promise<CatalogResponse> {
    return this.request<CatalogResponse>("/api/catalog");
  }

  /** GET /api/preview — free limited real cheapest comparable verdict. */
  preview(params: QuoteParams = {}): Promise<PreviewResponse> {
    return this.request<PreviewResponse>(`/api/preview${this.query({ ...params })}`);
  }

  /** GET /api/replay — free deterministic example with passages and hashes. */
  replay(): Promise<Record<string, unknown>> {
    return this.request<Record<string, unknown>>("/api/replay");
  }

  /** GET /api/fixing — latest fixing snapshot + chain verification. */
  fixing(): Promise<FixingResponse> {
    return this.request<FixingResponse>("/api/fixing");
  }

  /** GET /api/fixing/history?limit= — dated fixing entries. */
  fixingHistory(limit?: number): Promise<FixingHistoryResponse> {
    return this.request<FixingHistoryResponse>(
      `/api/fixing/history${this.query({ limit })}`,
    );
  }

  /** GET /api/live/feed — real live market board feed (poll every 15s). */
  liveFeed(): Promise<LiveFeedResponse> {
    return this.request<LiveFeedResponse>("/api/live/feed");
  }

  /**
   * GET /api/quote without payment. RackCite answers HTTP 402 with the x402 v2
   * exact challenge (0.02 USDC, eip155:143). This method returns the parsed
   * challenge instead of throwing, so callers can hand it to an x402 payment
   * client and retry the same URL with a PAYMENT-SIGNATURE header.
   */
  async quoteChallenge(params: QuoteParams = {}): Promise<QuoteChallenge> {
    const url = `${this.baseUrl}/api/quote${this.query({ ...params })}`;
    const resp = await this.fetchImpl(url, { headers: this.headers() });
    const text = await resp.text();
    let body: unknown = null;
    try {
      body = text ? JSON.parse(text) : null;
    } catch {
      body = text;
    }
    if (resp.status !== 402) {
      if (!resp.ok) {
        throw new RackCiteError(`Expected 402 challenge, got HTTP ${resp.status}`, resp.status, body);
      }
      throw new RackCiteError(
        "Expected 402 challenge but the request succeeded; was a payment header attached?",
        resp.status,
        body,
      );
    }
    const paymentRequiredHeader = resp.headers.get("payment-required");
    const obj = (body ?? {}) as Record<string, unknown>;
    return {
      status: 402,
      x402Version: Number(obj.x402Version ?? 2),
      error: typeof obj.error === "string" ? obj.error : undefined,
      resource: obj.resource ?? null,
      accepts: Array.isArray(obj.accepts) ? obj.accepts : [],
      paymentRequiredHeader,
      paymentRequired: paymentRequiredHeader ? decodeBase64Json(paymentRequiredHeader) : null,
    };
  }

  /** POST /mcp JSON-RPC 2.0 call (tools/list, tools/call, initialize). */
  mcp<T = unknown>(method: string, params?: Record<string, unknown>): Promise<McpResponse<T>> {
    return this.request<McpResponse<T>>("/mcp", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    });
  }
}

export default RackCiteClient;
