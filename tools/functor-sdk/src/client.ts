/** Error thrown when the debug runtime returns a non-2xx response. */
export class HttpError extends Error {
  readonly method: string;
  readonly url: string;
  readonly status: number;
  readonly body: string;

  constructor(method: string, url: string, status: number, body: string) {
    super(`${method} ${url} failed with status ${status}: ${body}`);
    this.method = method;
    this.url = url;
    this.status = status;
    this.body = body;
    this.name = "HttpError";
  }
}

/** Thin typed wrapper over fetch for the debug runtime's API.
 *
 * The functor debug runtime is not uniformly JSON: `/state` and `/scene` return
 * JSON, `/input` and `/time` return the literal text `ok`, and `/capture`
 * returns binary PNG. This client exposes one method per response shape. */
export class HttpClient {
  readonly baseUrl: string;
  private readonly timeoutMs: number;

  /** @param timeoutMs per-request timeout; prevents a stuck connection (TCP
   * accepted but no response) from hanging readiness polling forever. */
  constructor(baseUrl: string, timeoutMs = 10_000) {
    this.baseUrl = baseUrl;
    this.timeoutMs = timeoutMs;
  }

  /** GET a JSON body. */
  async getJson<T>(path: string): Promise<T> {
    const res = await this.send("GET", path);
    return JSON.parse(await res.text()) as T;
  }

  /** GET a plain-text body (also useful for JSON with a caller-owned schema). */
  async getText(path: string): Promise<string> {
    const res = await this.send("GET", path);
    return res.text();
  }

  /** POST a JSON body to an endpoint that replies with plain text (e.g. `ok`). */
  async postText(path: string, body?: unknown): Promise<string> {
    const res = await this.send("POST", path, body);
    return res.text();
  }

  /** POST a JSON body to an endpoint that replies with binary (e.g. a PNG). */
  async postBinary(
    path: string,
    body?: unknown,
    checkHeaders?: (headers: Headers) => void,
  ): Promise<Buffer> {
    const res = await this.send("POST", path, body);
    checkHeaders?.(res.headers);
    // A capture of a failing game is still a picture; don't let it pass quietly.
    const failing = res.headers.get("x-functor-step-error");
    if (failing) console.warn(`${path}: the game is failing: ${failing}`);
    return Buffer.from(await res.arrayBuffer());
  }

  /** POST a caller-provided body without JSON stringification. */
  async postRawText(
    path: string,
    body: string,
    contentType = "text/plain; charset=utf-8",
  ): Promise<string> {
    const res = await this.send("POST", path, body, contentType);
    return res.text();
  }

  /** POST caller-provided bytes without JSON stringification. */
  async postRawBinary(
    path: string,
    body: Uint8Array,
    contentType = "application/octet-stream",
  ): Promise<string> {
    const res = await this.send("POST", path, body, contentType, true);
    return res.text();
  }

  private async send(
    method: string,
    path: string,
    body?: unknown,
    rawContentType?: string,
    binary = false,
  ): Promise<Response> {
    const url = `${this.baseUrl}${path}`;
    const response = await fetch(url, {
      method,
      headers:
        body !== undefined
          ? { "Content-Type": rawContentType ?? "application/json" }
          : undefined,
      body:
        body === undefined
          ? undefined
          : binary
            ? (body as Uint8Array)
          : rawContentType === undefined
            ? JSON.stringify(body)
            : String(body),
      signal: AbortSignal.timeout(this.timeoutMs),
    });
    if (!response.ok) {
      throw new HttpError(method, url, response.status, await response.text());
    }
    return response;
  }
}
