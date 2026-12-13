// Store a resampled image without the original file path or EXIF, separately
// from the preferences that can be exported to other people.
import { useEffect, useState } from 'react'

async function imageStore(action: 'load' | 'clear' | 'save', blob?: Blob): Promise<Blob | null> {
  return new Promise((resolve, reject) => {
    const db = indexedDB.open('zhi-home', 1)
    db.onupgradeneeded = () => db.result.createObjectStore('images')
    db.onerror = () => reject(db.error)
    db.onblocked = () => reject(new Error('本机图片库正忙'))
    db.onsuccess = () => {
      const connection = db.result
      try {
        const tx = connection.transaction('images', action === 'load' ? 'readonly' : 'readwrite')
        const os = tx.objectStore('images')
        const req =
          action === 'load'
            ? os.get('home')
            : action === 'clear'
              ? os.delete('home')
              : os.put(blob, 'home')
        tx.oncomplete = () => {
          connection.close()
          resolve(req.result instanceof Blob ? req.result : null)
        }
        tx.onabort = () => {
          connection.close()
          reject(tx.error)
        }
      } catch (e) {
        connection.close()
        reject(e)
      }
    }
  })
}
async function encodePhoto(image: File): Promise<Blob> {
  if (
    !/^image\/(png|jpeg|webp|avif)$/.test(image.type) ||
    image.size < 1 ||
    image.size > 20 * 1024 * 1024
  ) {
    throw new Error('请选择 20 MB 以内的 JPG、PNG、WebP 或 AVIF 图片')
  }
  const bitmap = await createImageBitmap(image)
  try {
    const scale = Math.min(1, 2880 / Math.max(bitmap.width, bitmap.height))
    const canvas = new OffscreenCanvas(
      Math.max(1, Math.round(bitmap.width * scale)),
      Math.max(1, Math.round(bitmap.height * scale))
    )
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('无法读取图片')
    ctx.imageSmoothingQuality = 'high'
    ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
    return await canvas.convertToBlob({ type: 'image/webp', quality: 0.9 })
  } finally {
    bitmap.close()
  }
}

// A settings write and an IndexedDB transaction cannot share a transaction.
// Restore the old image if the preferences store rejects the layout change.
export async function storeWallpaper(
  image: File | null,
  commit: () => Promise<unknown>
): Promise<void> {
  const blob = image ? await encodePhoto(image) : null
  const previous = await imageStore('load')
  if (blob) await imageStore('save', blob)
  else await imageStore('clear')
  try {
    await commit()
  } catch (error) {
    if (previous) await imageStore('save', previous)
    else await imageStore('clear')
    throw error
  }
}

export function useWallpaper(load: boolean, revision: number): string {
  const [url, set] = useState('')
  useEffect(() => {
    let current = true
    let owned = ''
    set('')
    if (load)
      void imageStore('load')
        .then((image) => {
          if (!current || image?.type !== 'image/webp') return
          owned = URL.createObjectURL(image)
          set(owned)
        })
        .catch(() => {})
    return () => {
      current = false
      if (owned) URL.revokeObjectURL(owned)
    }
  }, [load, revision])
  return url
}
