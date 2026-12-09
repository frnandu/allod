/**
 * Gateway providers' logos, drawn after their own site icons (lnvps.net,
 * blesta.sovereignhybridcompute.com). Each keeps its own background, so it reads the same
 * on the light and the dark theme: LNVPS's blue ring and bolt sit on black, SHC's black
 * mark on its pale grey.
 */
type LogoProps = { size?: number; className?: string };

export function LnvpsLogo({ size = 20, className = "" }: LogoProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 180 180"
      role="img"
      aria-label="LNVPS logo"
      className={`shrink-0 rounded-md ring-1 ring-line ${className}`}
    >
      <rect width="180" height="180" fill="#050505" />
      <circle cx="90" cy="90" r="76" fill="none" stroke="#3a5386" strokeWidth="13" />
      <path
        d="M58 6L30 56h16l-4 38 28-50H54z"
        fill="#2fa9e3"
        transform="translate(90 90) scale(1.3) translate(-50 -50)"
      />
    </svg>
  );
}

export function ShcLogo({ size = 20, className = "" }: LogoProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 515 515"
      role="img"
      aria-label="Sovereign Hybrid Compute logo"
      className={`shrink-0 rounded-md ring-1 ring-line ${className}`}
    >
      <rect width="515" height="515" fill="#E8EBE9" />
      <g fill="#000">
        <path d="M202.233 127.208H228.498V117H286.134V127.208H312.399V117H370.036V127.208H407.974L364.782 175.33H149.85L106.659 127.208H144.597V117H202.233V127.208Z" />
        <path d="M397.145 275.548L384.013 298.28L392.858 303.384L364.04 353.268L355.195 348.164L342.062 370.896L350.908 376L322.089 425.884L313.244 420.78L294.275 453.615L274.17 392.172L381.636 206.15L444.932 192.829L425.963 225.664L434.809 230.768L405.991 280.652L397.145 275.548Z" />
        <path d="M118.787 275.548L131.92 298.28L123.074 303.384L151.892 353.268L160.738 348.164L173.87 370.896L165.025 376L193.843 425.884L202.689 420.78L221.658 453.615L241.763 392.172L134.297 206.15L71 192.829L89.969 225.664L81.1234 230.768L109.942 280.652L118.787 275.548Z" />
        <path d="M221.567 227.827L248.561 173.143H275.556L255.492 211.057L297.443 225.275L228.863 292.355L258.046 235.848L221.567 227.827Z" />
      </g>
    </svg>
  );
}
