/**
 * Who zerohead is, for an app's sign-in page (a client ID metadata document, PROTOCOL.md §14.1).
 * Its address is the client ID itself, so neither address here can ever change.
 */
export const CLIENT_DOCUMENT_PATH = "/app-sign-in/client.json";
export const RETURN_PATH = "/app-sign-in/return";
/** The computer's own return address, for a browser that is on that computer. */
export const LOOPBACK_RETURN_PATH = "/api/app-sign-in/return";

export function clientDocument(issuer: string): Record<string, unknown> {
  // An app matches a loopback address whatever its port (RFC 8252 §7.3). The usual port is
  // named too, for one that compares the whole address.
  const loopback = ["127.0.0.1", "localhost", "[::1]"].flatMap((host) =>
    ["", ":4747"].map((port) => `http://${host}${port}${LOOPBACK_RETURN_PATH}`),
  );
  return {
    client_id: `${issuer}${CLIENT_DOCUMENT_PATH}`,
    client_name: "zerohead",
    client_uri: "https://zerohead.app",
    logo_uri: `${issuer}/icons/icon-512.png`,
    policy_uri: "https://zerohead.app/privacy",
    redirect_uris: [`${issuer}${RETURN_PATH}`, ...loopback],
    application_type: "native",
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
    token_endpoint_auth_method: "none",
  };
}
