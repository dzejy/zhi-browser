import type { WebFrameMain } from 'electron'
import { buildAutofillScript } from './detector'

export async function performAutofill(
  frame: WebFrameMain,
  origin: string,
  username: string,
  password: string
): Promise<boolean> {
  try {
    const result = await frame.executeJavaScript(buildAutofillScript(origin, username, password), true)
    return Boolean(result)
  } catch {
    return false
  }
}
