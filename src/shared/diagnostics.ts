// Error messages and stacks from Chromium, Node and network libraries frequently
// contain a complete URL, local path, response body or credentials. Log only a
// fixed operation label and a known, non-user-controlled error code.
const codes = new Set([
  'ENOENT',
  'EACCES',
  'EPERM',
  'ENOSPC',
  'EROFS',
  'EBUSY',
  'EEXIST',
  'EINVAL',
  'EMFILE',
  'ECONNRESET',
  'ECONNREFUSED',
  'EPIPE',
  'ETIMEDOUT',
  'ENOTFOUND',
  'EAI_AGAIN',
  'ENETUNREACH',
  'ERR_SQLITE_ERROR',
  'ERR_INVALID_ARG_TYPE',
  'ERR_ABORTED',
  'ABORT_ERR'
])
export function diagnosticCode(reason: unknown): string {
  try {
    if (reason && typeof reason === 'object' && 'code' in reason) {
      const code = reason.code
      if (typeof code === 'string' && codes.has(code)) return code
    }
    if (reason instanceof TypeError) return 'TYPE'
    if (reason instanceof SyntaxError) return 'PARSE'
    if (reason instanceof RangeError) return 'RANGE'
  } catch {
    /* Never traverse a throwing getter again. */
  }
  return 'FAILED'
}
