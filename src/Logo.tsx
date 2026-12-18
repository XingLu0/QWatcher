import appIcon from "../icons/app-icon.svg?no-inline";

// 相邻文本已包含应用名，图标无需再被读屏软件朗读。
export default function Logo({ size = 30 }: { size?: number }) {
  return <img src={appIcon} width={size} height={size} alt="" draggable={false} style={{ flexShrink: 0 }} />;
}
