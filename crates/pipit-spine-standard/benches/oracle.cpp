// Local test driver only. All runtime translation units come from the pinned checkout.
#include <chrono>
#include <iomanip>
#include <iostream>
#include <memory>
#include <spine/SkeletonRenderer.h>
#include <spine/spine.h>
#include <stdexcept>
#include <vector>

using namespace spine;
SpineExtension *spine::getDefaultExtension() { return new DefaultSpineExtension(); }
struct Pages final : TextureLoader {
    void load(AtlasPage &page, const String &) override { page.texture = &page; }
    void unload(void *) override {}
};
#include <atomic>
#include <cmath>
#include <cstring>
#include <thread>
#include <unordered_set>

constexpr float dt = 1.f / 60.f;
struct Trace {
    std::vector<float> values;
    void add(float x) { values.push_back(x); }
    void string(const String &x) {
        add(x.length());
        for (size_t i = 0; i < x.length(); ++i)
            add((unsigned char)x.buffer()[i]);
    }
};
// Read a second process's trace in lockstep, without storing a population.
struct Verify {
    double worst[7] = {};
    std::vector<float> peer;
    size_t samples = 0, events = 0;
    bool rig;
    explicit Verify(bool masked) : rig(masked) {}
    void fail(const char *why, size_t k = 0) {
        std::cerr << "sample=" << samples << " " << why << " component=" << k;
        if (k < peer.size())
            std::cerr << " rust=" << std::setprecision(10) << peer[k];
        std::cerr << std::endl;
        std::exit(4);
    }
    void check(int field, double diff, size_t k) {
        if (!std::isfinite(diff) || (diff > 0.001 && (field != 5 || rig))) {
            std::cerr << "metric=" << field << " diff=" << diff << " ";
            fail("parity", k);
        }
        worst[field] = std::max(worst[field], diff);
    }
    void compare(uint32_t *h, const std::vector<float> &v) {
        uint32_t header[5];
        ++samples;
        if (fread(header, 4, 5, stdin) != 5 || memcmp(h, header, 20))
            fail("different sizes");
        if (!h[0] || !h[2] || !h[3] || h[2] % 4 || h[3] % 3 ||
            (rig && (h[1] != 8 || h[2] <= 32 || h[3] <= 12)))
            fail("empty geometry");
        peer.resize(v.size());
        if (fread(peer.data(), 4, v.size(), stdin) != v.size())
            fail("short record");
        size_t xy = h[0] + h[1], tri = xy + h[2];
        for (size_t k = 0; k < tri; ++k) {
            int field = k < h[0] ? 0 : k < xy ? 1 : 2 + int((k - xy) % 4 >= 2);
            check(field, std::abs(double(v[k]) - peer[k]), k);
        }
        for (size_t k = tri; k < v.size(); ++k)
            if (!std::isfinite(v[k]) || v[k] != peer[k])
                fail(k < tri + h[3] ? "index" : "event", k);
        if (h[4])
            ++events;
        for (int axis = 0; axis < 2; ++axis) {
            float lo = v[xy + axis], hi = lo, l = peer[xy + axis], r = l;
            for (size_t k = xy + axis; k < tri; k += 4) {
                lo = std::min(lo, v[k]);
                hi = std::max(hi, v[k]);
                l = std::min(l, peer[k]);
                r = std::max(r, peer[k]);
            }
            check(4, std::max(std::abs(lo - l), std::abs(hi - r)), xy);
        }
        auto area = [&](const std::vector<float> &p) {
            double sum = 0;
            for (size_t k = tri; k < tri + h[3] - (rig ? 12 : 0); k += 3) {
                auto vertex = [&](size_t j) {
                    if (p[j] < 0 || p[j] >= h[2] / 4)
                        fail("index range", j);
                    return xy + 4 * size_t(p[j]);
                };
                auto a = vertex(k), b = vertex(k + 1), c = vertex(k + 2);
                double x = p[a], y = p[a + 1];
                sum += std::abs((p[b] - x) * (p[c + 1] - y) - (p[b + 1] - y) * (p[c] - x)) * 0.5;
            }
            return sum;
        };
        double ref = area(v), diff = std::abs(ref - area(peer));
        check(5, diff, xy);
        check(6, diff / std::max(1., ref), xy);
    }
};
struct Actor final : AnimationStateListenerObject {
    Skeleton skeleton;
    Trace events;
    AnimationState state;
    SkeletonRenderer renderer;
    RenderCommand *draw = nullptr;
    bool physics;
    float x = 0, y = 0, sx = 1, sy = 1, tint = 1;
    Actor(SkeletonData &data, AnimationStateData &mix, const char *base, const char *layer, int i, bool crowd,
          bool minority, float start)
        : skeleton(data), state(mix), physics(!crowd || minority) {
        state.setAnimation(0, base, true).setTrackTime(start);
        if (std::string(layer) != "-" || minority) {
            auto &second = state.setAnimation(1, std::string(layer) == "-" ? base : layer, true);
            second.setAlpha(0.35f);
            second.setTrackTime(start + (minority && std::string(layer) == "-" ? 0.137f : 0.f));
        }
        if (crowd) {
            x = float(i % 320) * 0.25f;
            y = float(i / 320) * 0.25f;
            sx = (i % 2 ? -1.f : 1.f) * (0.75f + (i % 17) / 64.f);
            sy = 0.75f + (i % 13) / 64.f;
            tint = 0.5f + (i % 127) / 256.f;
        }
        state.setListener(this);
    }
    void callback(AnimationState *, EventType type, TrackEntry *entry, Event *event) override {
        if (type != EventType_Complete && type != EventType_Event)
            return;
        events.add(entry->getTrackIndex());
        events.add(event ? 1 : 0);
        if (event) {
            events.string(event->getData().getName());
            events.add(event->getTime());
            events.add(event->getInt());
            events.add(event->getFloat());
            events.string(event->getString());
            events.add(event->getVolume());
            events.add(event->getBalance());
        }
    }
    void step() {
        events.values.clear();
        state.update(dt);
        state.apply(skeleton);
        skeleton.update(dt);
        skeleton.updateWorldTransform(physics ? Physics_Update : Physics_None);
        draw = renderer.render(skeleton);
    }
    void dump(Trace &out, Verify *verify) {
        auto &v = out.values;
        v.clear();
        auto point = [&](float a, float b) {
            out.add(x + sx * a);
            out.add(y + sy * b);
        };
        for (size_t i = 0; i < skeleton.getBones().size(); ++i) {
            auto *bone = skeleton.getBones()[i];
            auto &b = bone->getAppliedPose();
            out.add(sx * b.getA());
            out.add(sx * b.getB());
            out.add(sy * b.getC());
            out.add(sy * b.getD());
            if (bone->isActive())
                point(b.getWorldX(), b.getWorldY());
            else {
                out.add(b.getWorldX());
                out.add(b.getWorldY());
            }
        }
        auto bones = v.size();
        for (size_t i = 0; i < skeleton.getSlots().size(); ++i) {
            auto &slot = *skeleton.getSlots()[i];
            auto *a = slot.getAppliedPose().getAttachment();
            if (!a || !a->getRTTI().isExactly(MeshAttachment::rtti))
                continue;
            auto &mesh = *static_cast<MeshAttachment *>(a);
            std::vector<float> xy(mesh.getWorldVerticesLength());
            mesh.computeWorldVertices(skeleton, slot, 0, xy.size(), xy.data(), 0, 2);
            for (size_t j = 0; j < xy.size(); j += 2)
                point(xy[j], xy[j + 1]);
        }
        auto points = v.size();
        for (auto *c = draw; c; c = c->next)
            for (int i = 0; i < c->numVertices * 2; i += 2) {
                point(c->positions[i], c->positions[i + 1]);
                out.add(c->uvs[i]);
                out.add(c->uvs[i + 1]);
            }
        auto vertices = v.size();
        int offset = 0;
        for (auto *c = draw; c; c = c->next) {
            for (int i = 0; i < c->numIndices; ++i)
                out.add(offset + c->indices[i]);
            offset += c->numVertices;
        }
        uint32_t header[] = {uint32_t(bones), uint32_t(points - bones), uint32_t(vertices - points),
                             uint32_t(v.size() - vertices), uint32_t(events.values.size())};
        v.insert(v.end(), events.values.begin(), events.values.end());
        if (verify) {
            verify->compare(header, v);
            return;
        }
        fwrite(header, sizeof(header), 1, stdout);
        fwrite(v.data(), sizeof(float), v.size(), stdout);
    }
};
using Actors = std::vector<std::unique_ptr<Actor>>;
struct OraclePool {
    Actors &actors;
    int n;
    std::vector<std::thread> workers;
    std::atomic<int> generation{0}, done{0};
    OraclePool(Actors &a, int count) : actors(a), n(count) {
        for (int i = 1; i < n; ++i)
            workers.emplace_back([this, i] {
                int last = 0;
                for (;;) {
                    int g = generation.load();
                    if (g < 0)
                        return;
                    if (g == last) {
                        std::this_thread::yield();
                        continue;
                    }
                    last = g;
                    step(i);
                    done.fetch_add(1);
                }
            });
    }
    ~OraclePool() {
        generation.store(-1);
        for (auto &w : workers)
            w.join();
    }
    void step(int lane) {
        for (size_t i = actors.size() * lane / n; i < actors.size() * (lane + 1) / n; ++i)
            actors[i]->step();
    }
    void tick() {
        if (n > 1) {
            done.store(0);
            generation.fetch_add(1);
        }
        step(0);
        while (done.load() < n - 1)
            std::this_thread::yield();
        asm volatile("" : : "r"(actors.data()) : "memory");
    }
};
int main(int argc, char **argv) {
    if (argc != 11)
        return 2;
    Pages pages;
    Atlas atlas(argv[2], &pages);
    SkeletonJson json(atlas);
    SkeletonBinary binary(atlas);
    const bool text = std::string(argv[1]).find(".json") != std::string::npos;
    std::unique_ptr<SkeletonData> data(text ? json.readSkeletonDataFile(argv[1])
                                            : binary.readSkeletonDataFile(argv[1]));
    if (!data) {
        std::cerr << (text ? json.getError() : binary.getError()).buffer() << '\n';
        return 1;
    }
    AnimationStateData mix(*data);
    int count = std::stoi(argv[5]), frames = std::stoi(argv[6]);
    bool dump = std::string(argv[7]) == "dump";
    std::string mode = argv[8];
    int threads = std::stoi(argv[9]), warm = std::stoi(argv[10]);
    float duration = data->findAnimation(argv[3])->getDuration();
    bool crowd = mode == "aligned" || mode == "mixed";
    Actors actors;
    std::unordered_set<float> phases;
    for (int i = 0; i < count; ++i) {
        bool minority = mode == "mixed" && i % 10 == 0;
        float start = crowd && !minority ? float(i % int(std::round(duration * 60))) * dt
                                         : float(std::fmod((i + 1) * 0.6180339887498949, 1.) * duration);
        if ((!crowd || minority) && !phases.insert(start).second)
            return 3;
        actors.emplace_back(new Actor(*data, mix, argv[3], argv[4], i, crowd, minority, start));
    }
    OraclePool pool(actors, threads);
    bool check = std::string(argv[7]) == "verify";
    if (dump || check) {
        Trace trace;
        Verify verify(std::string(argv[4]) != "-");
        for (int j = 0; j < frames + warm; ++j) {
            pool.tick();
            for (auto &a : actors)
                a->dump(trace, check ? &verify : nullptr);
        }
        if (check) {
            if (fgetc(stdin) != EOF)
                return 5;
            std::cout << verify.samples << ' ' << verify.events;
            for (double d : verify.worst)
                std::cout << ' ' << std::setprecision(8) << d;
            std::cout << std::endl;
        }
        return 0;
    }
    for (int j = 0; j < warm; ++j)
        pool.tick();
    auto begin = std::chrono::steady_clock::now();
    for (int j = 0; j < frames; ++j)
        pool.tick();
    auto elapsed = std::chrono::steady_clock::now() - begin;
    long long triangles = 0;
    for (auto &a : actors)
        for (auto *c = a->draw; c; c = c->next)
            triangles += c->numIndices / 3;
    std::cout << std::chrono::duration_cast<std::chrono::nanoseconds>(elapsed).count() << ' ' << triangles
              << '\n';
}
