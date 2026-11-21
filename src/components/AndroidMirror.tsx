import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { api, errText } from "../lib/api";
import { isTauri } from "../lib/mock";
import { t } from "../lib/i18n";
import type { AndroidDevice } from "../lib/types";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import Icon from "./Icon";

interface Props {
  open: boolean;
  serial: string;
  onOpenChange: (v: boolean) => void;
}

/**
 * Android 屏幕镜像面板。
 *
 * 帧由后端以 JPEG base64 推回来（`android-mirror://frame`），这里只负责贴图；
 * 点击 / 拖拽换算成设备坐标后走 adb input，所以镜像本身是只读的视频流，
 * 交互不依赖 scrcpy 的控制通道。
 */
export default function AndroidMirror({ open, serial, onOpenChange }: Props) {
  const [devices, setDevices] = useState<AndroidDevice[]>([]);
  const [device, setDevice] = useState(serial);
  const [frame, setFrame] = useState<string | null>(null);
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  /** 当前镜像的设备（点击 / 按键都发给它，而不是下拉里可能刚改的值） */
  const activeRef = useRef("");
  const downRef = useRef<{ x: number; y: number; t: number } | null>(null);

  useEffect(() => {
    if (!open) return;
    setDevice(serial);
    void api
      .androidDevices()
      .then((d) => {
        setDevices(d);
        if (!serial && d[0]) setDevice(d[0].serial);
      })
      .catch(() => setDevices([]));
  }, [open, serial]);

  const stop = useCallback(() => {
    activeRef.current = "";
    setFrame(null);
    if (isTauri()) void api.androidMirrorStop().catch(() => {});
  }, []);

  const start = useCallback(async (target: string) => {
    if (!target) {
      setErr(t("没有检测到 Android 设备"));
      return;
    }
    if (!isTauri()) {
      setErr(t("浏览器预览不支持屏幕镜像，请在 MacRPA App 内使用"));
      return;
    }
    setErr(null);
    setStarting(true);
    setSize(null);
    try {
      await api.androidMirrorStart(target);
      activeRef.current = target;
    } catch (e) {
      setErr(errText(e));
    } finally {
      setStarting(false);
    }
  }, []);

  // 打开面板 → 自动开流；关闭 / 切设备 → 先停旧流
  useEffect(() => {
    if (!open) {
      stop();
      return;
    }
    void start(device);
    return stop;
  }, [open, device, start, stop]);

  // 后端的帧 / 分辨率 / 结束事件
  useEffect(() => {
    if (!open || !isTauri()) return;
    let dead = false;
    const offs: Array<() => void> = [];
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      const offSize = await listen<{ width: number; height: number }>(
        "android-mirror://size",
        (e) => {
          if (!dead) setSize(e.payload);
        }
      );
      const offFrame = await listen<string>("android-mirror://frame", (e) => {
        if (!dead) setFrame(`data:image/jpeg;base64,${e.payload}`);
      });
      const offEnd = await listen<string>("android-mirror://end", (e) => {
        if (dead) return;
        const msg = String(e.payload ?? "");
        if (msg) setErr(msg);
        activeRef.current = "";
      });
      if (dead) {
        offSize();
        offFrame();
        offEnd();
        return;
      }
      offs.push(offSize, offFrame, offEnd);
    })();
    return () => {
      dead = true;
      for (const off of offs) off();
    };
  }, [open]);

  /** 屏幕坐标 → 设备像素坐标 */
  const toDevice = (el: HTMLElement, clientX: number, clientY: number) => {
    const r = el.getBoundingClientRect();
    if (!size || r.width === 0) return null;
    const x = Math.round(((clientX - r.left) / r.width) * size.width);
    const y = Math.round(((clientY - r.top) / r.height) * size.height);
    if (x < 0 || y < 0 || x >= size.width || y >= size.height) return null;
    return { x, y };
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    downRef.current = { x: e.clientX, y: e.clientY, t: Date.now() };
  };

  /** 位移很小 = 点击；拖出 12px 以上 = 滑动 */
  const onPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const d = downRef.current;
    downRef.current = null;
    const target = activeRef.current;
    if (!d || !target) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    if (Math.hypot(dx, dy) < 12) {
      const p = toDevice(e.currentTarget, e.clientX, e.clientY);
      if (p) void api.androidMirrorTap(target, p.x, p.y).catch(() => {});
      return;
    }
    const a = toDevice(e.currentTarget, d.x, d.y);
    const b = toDevice(e.currentTarget, e.clientX, e.clientY);
    if (a && b) {
      const ms = Math.min(600, Math.max(120, Date.now() - d.t));
      void api.androidMirrorSwipe(target, a.x, a.y, b.x, b.y, ms).catch(() => {});
    }
  };

  const pressKey = (key: string) => {
    const target = activeRef.current;
    if (target) void api.androidMirrorKey(target, key).catch(() => {});
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-[420px]">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Icon name="smartphone" size={16} />
            {t("屏幕镜像")}
          </DialogTitle>
          <DialogDescription>
            {t("实时查看手机画面：点按 = 点击，拖动 = 滑动。手机需保持解锁。")}
          </DialogDescription>
        </DialogHeader>

        {devices.length > 1 && (
          <Select value={device} onValueChange={setDevice}>
            <SelectTrigger className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {devices.map((d) => (
                <SelectItem key={d.serial} value={d.serial}>
                  {d.model ? `${d.model}（${d.serial}）` : d.serial}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}

        <div
          className="relative flex min-h-[360px] cursor-crosshair items-center justify-center overflow-hidden rounded-[10px] border border-[var(--line-2)] bg-[var(--fill-1)] select-none"
          onPointerDown={onPointerDown}
          onPointerUp={onPointerUp}
        >
          {frame ? (
            <img
              src={frame}
              alt={t("手机屏幕")}
              draggable={false}
              className="max-h-[64vh] w-auto max-w-full object-contain"
            />
          ) : (
            <div className="flex flex-col items-center gap-2 p-6 text-center text-[12px] text-[var(--text-3)]">
              <Icon name="smartphone" size={28} />
              <span>
                {starting ? t("正在连接手机…") : t("等待画面…")}
              </span>
              {size && (
                <span>
                  {size.width} × {size.height}
                </span>
              )}
            </div>
          )}
        </div>

        {err && <span className="text-[12px] text-[var(--danger)]">{err}</span>}

        <div className="flex items-center justify-center gap-1.5">
          <Button size="sm" variant="ghost" onClick={() => pressKey("KEYCODE_BACK")}>
            <Icon name="arrow-left" size={12} />
            {t("返回")}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => pressKey("KEYCODE_HOME")}>
            <Icon name="home" size={12} />
            {t("主屏")}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => pressKey("KEYCODE_APP_SWITCH")}>
            <Icon name="layers" size={12} />
            {t("最近任务")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
