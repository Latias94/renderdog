"""One-shot qrenderdoc TargetControl worker."""

import json
import os
import time


def capture(req, rd):
    rd.InitialiseReplay(rd.GlobalEnvironment(), [])
    try:
        target = rd.CreateTargetControl(req["host"], int(req["target_ident"]), "renderdog", True)
        if target is None:
            raise RuntimeError("CreateTargetControl failed (target may have exited)")
        try:
            target.TriggerCapture(int(req["num_frames"]))
            deadline = time.monotonic() + float(req["timeout_s"])
            while time.monotonic() < deadline:
                msg = target.ReceiveMessage(None)
                if msg is None:
                    time.sleep(0.01)
                    continue
                if msg.type == rd.TargetControlMessageType.Disconnected:
                    raise RuntimeError("Target exited or disconnected before NewCapture")
                if msg.type == rd.TargetControlMessageType.NewCapture:
                    cap = msg.newCapture
                    return dict(ok=True, capture_path=str(cap.path), frame_number=int(cap.frameNumber),
                                api=str(cap.api))
            raise TimeoutError("Timed out waiting for NewCapture after {}s".format(req["timeout_s"]))
        finally:
            target.Shutdown()
    finally:
        rd.ShutdownReplay()


def main():
    try:
        import renderdoc as rd
        with open(os.environ["RENDERDOG_CAPTURE_REQ"], encoding="utf-8") as stream:
            result = capture(json.load(stream), rd)
    except Exception as exc:
        result = dict(ok=False, error=str(exc))
    with open(os.environ["RENDERDOG_CAPTURE_RESP"], "w", encoding="utf-8") as stream:
        json.dump(result, stream)


if __name__ == "__main__":
    main()
    raise SystemExit(0)
