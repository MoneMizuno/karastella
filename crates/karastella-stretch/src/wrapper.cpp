// Signalsmith Stretch 的薄 C 介面（給 Rust 呼叫）。
// 交錯排列的 f32 進出；例外一律在這裡攔下、回傳錯誤碼，不讓它穿過 FFI 邊界。

#include <exception>
#include <vector>

#include "signalsmith-stretch/signalsmith-stretch.h"

namespace {

struct Planar {
	std::vector<std::vector<float>> ch;

	void resize(int channels, int frames) {
		ch.resize(channels);
		for (auto &c : ch) c.resize(frames > 0 ? frames : 0);
	}
	float *operator[](int c) { return ch[c].data(); }
};

struct Handle {
	signalsmith::stretch::SignalsmithStretch<float> stretch;
	int channels = 0;
	Planar in, out;

	void deinterleave(const float *src, int frames) {
		in.resize(channels, frames);
		for (int i = 0; i < frames; ++i)
			for (int c = 0; c < channels; ++c) in.ch[c][i] = src[i * channels + c];
	}
};

}  // namespace

extern "C" {

void *kst_new(int channels, float sample_rate) {
	if (channels <= 0 || !(sample_rate > 0)) return nullptr;
	try {
		auto *h = new Handle();
		h->channels = channels;
		h->stretch.presetDefault(channels, sample_rate);
		return h;
	} catch (...) {
		return nullptr;
	}
}

void kst_free(void *p) { delete static_cast<Handle *>(p); }

int kst_input_latency(const void *p) { return static_cast<const Handle *>(p)->stretch.inputLatency(); }

int kst_output_latency(const void *p) { return static_cast<const Handle *>(p)->stretch.outputLatency(); }

int kst_output_seek_length(const void *p, double rate) {
	return static_cast<const Handle *>(p)->stretch.outputSeekLength(static_cast<float>(rate));
}

// 重設並對齊：之後 process 輸出的第一個取樣就是 input 的第一個取樣（input 要給 outputSeekLength 那麼長）。
int kst_output_seek(void *p, const float *input, int frames) {
	auto *h = static_cast<Handle *>(p);
	try {
		h->deinterleave(input, frames);
		h->stretch.outputSeek(h->in, frames);
		return 0;
	} catch (...) {
		return -1;
	}
}

int kst_process(void *p, const float *input, int in_frames, float *output, int out_frames) {
	auto *h = static_cast<Handle *>(p);
	try {
		h->deinterleave(input, in_frames);
		h->out.resize(h->channels, out_frames);
		h->stretch.process(h->in, in_frames, h->out, out_frames);
		for (int i = 0; i < out_frames; ++i)
			for (int c = 0; c < h->channels; ++c) output[i * h->channels + c] = h->out.ch[c][i];
		return 0;
	} catch (...) {
		return -1;
	}
}

}  // extern "C"
