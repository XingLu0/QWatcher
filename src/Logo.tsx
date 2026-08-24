/** 应用 logo：与 icons/app-icon.svg 1:1 同源的内联 SVG（几何见该文件头注释）。
 *  应用内所有 logo 一律走本组件，保证与桌面/托盘图标永远一致，不再出现「文字 Q」。 */
export default function Logo({ size = 30 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 1024 1024"
      xmlns="http://www.w3.org/2000/svg"
      role="img"
      aria-label="QWatcher"
      style={{ flexShrink: 0 }}
    >
      <defs>
        <linearGradient id="logo-bg" x1="256" y1="0" x2="768" y2="1024" gradientUnits="userSpaceOnUse">
          <stop offset="0" stopColor="#4e8dde" />
          <stop offset="1" stopColor="#7242e8" />
        </linearGradient>
      </defs>
      <rect width="1024" height="1024" rx="180" fill="url(#logo-bg)" />
      {/* Q 环：344° 圆弧，下端 73.5° 圆头端帽，上端 41° 藏于尾杠之下 */}
      <path
        d="M 497 734 A 237 237 0 1 1 676 653"
        fill="none"
        stroke="#ffffff"
        strokeWidth="138"
        strokeLinecap="round"
      />
      {/* 尾巴：45° 圆头粗斜杠 */}
      <line x1="583" y1="583" x2="756" y2="756" stroke="#ffffff" strokeWidth="108" strokeLinecap="round" />
      {/* 右上小圆点 */}
      <circle cx="821" cy="200" r="54" fill="#ffffff" />
    </svg>
  );
}
