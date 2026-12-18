import { test } from "node:test";
import assert from "node:assert/strict";
import { listenerState, channelState, invalidKeywords, PendingSettings, watchEntries } from "../src/settingsModel.ts";

test("本地编辑与托盘操作合并，延迟提交只发送修改过的字段", () => {
  const queue = new PendingSettings();
  queue.edit({ opacity: 0.5 });
  queue.edit({ watchlist: ["小队"] });
  const remote = { opacity: 0.8, watchlist: [], paused: true, overlay_locked: true, overlay_x: -300 };
  assert.deepEqual(queue.merge(remote), { ...remote, opacity: 0.5, watchlist: ["小队"] });
  assert.deepEqual(queue.begin(), { opacity: 0.5, watchlist: ["小队"] });
  queue.edit({ opacity: 0.3 });
  assert.equal(queue.begin(), null);
  assert.equal(queue.merge(remote).opacity, 0.3);
  queue.finish(true);
  assert.deepEqual(queue.begin(), { opacity: 0.3 });
  queue.finish(true);
  assert.equal(queue.pending, false);
});

test("写入失败重试保留本批改动和后来输入的新值", () => {
  const queue = new PendingSettings();
  queue.edit({ font_size: 20, opacity: 1 });
  queue.begin();
  queue.edit({ opacity: 0.6 });
  queue.finish(false);
  assert.deepEqual(queue.begin(), { font_size: 20, opacity: 0.6 });
});

test("通道停用和暂停优先于缓存状态，恢复后仍能看见真实错误", () => {
  const status = { ok: false, detail: "缺少权限" };
  assert.equal(channelState(false, true, status).label, "已停用");
  assert.equal(channelState(true, true, status).label, "已暂停");
  assert.equal(channelState(true, false, status).label, "异常");
  assert.equal(channelState(true, false, null).label, "连接中");
  assert.equal(channelState(true, false, { ok: true, waiting: true }).label, "等待 QQ");
});

test("关注词去除空行和整行重复，单字符提示覆盖别名及 Unicode 码点", () => {
  assert.deepEqual(watchEntries(" 小队 | 开黑 \n\n好友\n好友 "), ["小队 | 开黑", "好友"]);
  assert.equal(invalidKeywords("开黑|A"), true);
  assert.equal(invalidKeywords("开黑|𠀀"), true);
  assert.equal(invalidKeywords("开黑|队友"), false);
});

test("顶栏根据启用的通道汇总状态，异常和暂停不能伪装成正常监听", () => {
  const cfg = { notify_enabled: true, uia_enabled: true, paused: false };
  const status = { notify: { ok: true }, uia: { ok: false } };
  assert.equal(listenerState(cfg, status).label, "部分异常");
  assert.equal(listenerState({ ...cfg, uia_enabled: false }, status).label, "监听中");
  assert.equal(listenerState({ ...cfg, notify_enabled: false }, status).label, "通道异常");
  assert.equal(listenerState({ ...cfg, paused: true }, status).label, "已暂停");
  assert.equal(listenerState(cfg, { notify: null, uia: null }).label, "连接中");
  assert.equal(listenerState(cfg, { notify: null, uia: { ok: true, waiting: true } }).label, "等待 QQ");
  assert.equal(listenerState({ ...cfg, notify_enabled: false, uia_enabled: false }, status).label, "通道已停用");
});
