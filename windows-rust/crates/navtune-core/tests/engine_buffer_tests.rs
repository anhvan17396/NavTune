use navtune_core::audio::{DriftController, FrameRing};

#[test]
fn ring_keeps_order_across_wrap_around() {
    let mut ring = FrameRing::new(64, 2);
    let mut data = [0.0f32; 200];
    let mut read = [0.0f32; 200];
    let mut next = 0;
    let mut expected = 0;
    for _ in 0..50 {
        for i in 0..40 {
            data[i] = next as f32;
            next += 1;
        }
        ring.write(&data, 20);
        let got = ring.read(&mut read, 20, 0);
        assert_eq!(20, got);
        for i in 0..40 {
            assert_eq!(expected as f32, read[i]);
            expected += 1;
        }
    }
}

#[test]
fn ring_prebuffers_and_zero_fills_on_underrun() {
    let mut ring = FrameRing::new(256, 1);
    let data: Vec<f32> = (1..=10).map(|i| i as f32).collect();
    let mut read = [0.0f32; 16];
    ring.write(&data, 10);
    assert_eq!(0, ring.read(&mut read, 16, 20));
    assert!(read.iter().all(|&v| v == 0.0));
    ring.write(&data, 10);
    assert_eq!(16, ring.read(&mut read, 16, 20));
    assert_eq!(4, ring.read(&mut read, 16, 20));
    assert_eq!(0.0, read[4]);
    assert!(ring.is_prebuffering());
    assert_eq!(1, ring.underruns());
}

#[test]
fn ring_drops_oldest_when_full() {
    let mut ring = FrameRing::new(64, 1);
    let data: Vec<f32> = (0..100).map(|i| i as f32).collect();
    let mut read = [0.0f32; 64];
    ring.write(&data, 100);
    assert_eq!(64, ring.count());
    ring.read(&mut read, 64, 0);
    assert_eq!(36.0, read[0]);
    assert_eq!(99.0, read[63]);
}

#[test]
fn drift_controller_holds_queue_at_target() {
    for drift in [200e-6, -200e-6, 35e-6, 0.0] {
        let rate = 48000.0;
        let target = 0.025 * rate;
        let mut controller = DriftController::new(rate, target);
        let mut queue = target;
        let mut render_debt = 0.0;
        let mut correction = 0.0;
        let mut min_queue = f64::MAX;
        let mut max_queue = 0.0f64;
        let mut correction_sum = 0.0;
        let mut min_corr = f64::MAX;
        let mut max_corr = f64::MIN;
        let mut samples = 0usize;
        let mut rng_state = 1u64;
        let mut next_rand = || {
            rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((rng_state >> 33) as f64) / (u32::MAX as f64)
        };

        let mut packet = 0u64;
        let mut render_event = 1u64;
        let next_capture = |pkt: u64| 0.0037 + pkt as f64 * 0.010 / (1.0 + drift);
        let mut capture_at = next_capture(packet);
        let mut render_at = render_event as f64 * 0.010 + (next_rand() - 0.5) * 0.002;
        let mut last_packet_at = 0.0;

        while capture_at.min(render_at) < 180.0 {
            if capture_at <= render_at {
                queue += 480.0;
                packet += 1;
                last_packet_at = capture_at;
                capture_at = next_capture(packet);
                continue;
            }
            render_debt += 480.0 * (1.0 + correction);
            let pulled = render_debt as i64 as f64;
            render_debt -= pulled;
            queue -= pulled;
            correction = controller.update(queue, 0.010, render_at - last_packet_at);
            if render_at > 60.0 {
                min_queue = min_queue.min(queue);
                max_queue = max_queue.max(queue);
                correction_sum += correction;
                min_corr = min_corr.min(correction);
                max_corr = max_corr.max(correction);
                samples += 1;
            }
            render_event += 1;
            render_at = render_event as f64 * 0.010 + (next_rand() - 0.5) * 0.002;
        }
        let mean_corr = correction_sum / samples as f64;
        assert!(min_queue > 0.0, "queue ran dry for drift {drift}");
        assert!(max_queue < target + 0.015 * rate, "latency built up for drift {drift}");
        assert!((controller.average_fill() - target).abs() < 0.004 * rate);
        assert!((mean_corr - drift).abs() < 20e-6);
        assert!(max_corr - min_corr < 300e-6);
    }
}
