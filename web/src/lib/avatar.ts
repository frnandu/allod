// Pictures the owner uploads for an account: scaled down in the browser before they are
// sent, which also drops the photo's metadata (camera, place).

export const AVATAR_SIZE = 256;
export const AVATAR_MAX_BYTES = 512 * 1024;
export const AVATAR_TYPES = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/** The picture cropped to a centred square of 256 px, as WebP (PNG where the browser
 * cannot write WebP). Falls back to the file itself when it cannot be drawn here. */
export async function squareAvatar(file: Blob): Promise<Blob> {
  try {
    const bitmap = await createImageBitmap(file);
    const side = Math.min(bitmap.width, bitmap.height);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = Math.min(AVATAR_SIZE, side);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("no canvas");
    ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, canvas.width, canvas.height);
    bitmap.close();
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/webp", 0.9));
    if (blob) return blob;
  } catch {
    // Not drawable here: send the file as it is, the server checks it.
  }
  return file;
}
