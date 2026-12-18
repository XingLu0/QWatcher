import { test } from "node:test";
import assert from "node:assert/strict";
import { FADE_MS, nextBoundary, reduceOverlay } from "../src/overlayState.ts";

const config = { overlay_locked: true, auto_hide_seconds: 2, max_messages: 50 };
const initial = { config, now: 0, messages: [] };
const append = (state, id, now) => reduceOverlay(state, { type: "message", message: { id, at: now }, now });
const configure = (state, patch, now) =>
  reduceOverlay(state, { type: "config", config: { ...state.config, ...patch }, now });

test("高频消息不会推迟旧卡的渐隐和移除", () => {
  let state = append(initial, 0, 0);
  for (let i = 1; i < 16; i++) {
    state = append(state, i, i * 100);
    assert.equal(nextBoundary(state), 2000 - FADE_MS);
  }
  state = reduceOverlay(state, { type: "tick", now: 2000 - FADE_MS });
  assert.equal(nextBoundary(state), 2100 - FADE_MS);
  state = append(state, 16, 2000);
  assert.equal(state.messages.length, 16);
  assert.equal(state.messages.at(-1).id, 1);
  state = reduceOverlay(state, { type: "tick", now: 5000 });
  assert.deepEqual(state.messages, []);
  assert.equal(nextBoundary(state), null);
});

test("同毫秒不同卡片保留各自标识，降低上限立即裁剪且不复活", () => {
  let state = append(append(initial, 1, 1), 2, 1);
  const first = state.messages[1];
  state = append(state, 3, 1);
  assert.equal(state.messages[2], first);
  assert.deepEqual(
    state.messages.map((m) => m.id),
    [3, 2, 1],
  );
  state = configure(state, { max_messages: 1 }, 1);
  state = configure(state, { max_messages: 50 }, 1);
  assert.deepEqual(
    state.messages.map((m) => m.id),
    [3],
  );
  assert.equal(nextBoundary(reduceOverlay(state, { type: "clear", now: 3 })), null);
});

test("解锁或设置永不过期时没有定时器，恢复计时立即移除过期卡片", () => {
  for (const patch of [{ overlay_locked: false }, { auto_hide_seconds: 0 }]) {
    let state = configure(append(initial, 1, 0), patch, 500);
    assert.equal(nextBoundary(state), null);
    state = append(state, 2, 5000);
    assert.equal(state.messages.length, 2);
    state = configure(state, config, 5001);
    assert.equal(state.messages.length, 1);
    assert.equal(nextBoundary(state), 7000 - FADE_MS);
  }
});
