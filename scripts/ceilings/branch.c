/* Compile instead of simulation.c in an isolated NewtonWars referee checkout.
 * The recorder and replay use the same upstream simulation. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "simulation.h"
#include "config.h"
#include "network.h"

static int tick;
static uint64_t digest;
static void mix(const void *p, size_t n) {
    const unsigned char *b = p;
    while (n--) digest = (digest ^ *b++) * UINT64_C(1099511628211);
}
#define MIX(x) mix(&(x), sizeof(x))

#ifdef BRANCH_REPLAY
void allSendShotBegin(SimShot *s) {}
void allSendShotFinished(SimShot *s) {}
void allSendPlayerPos(int p) {}
void allSendKillMessage(int p, int q) {}
void sendPlanets(int p) {}
#endif

static void begin(SimShot *s) {
    printf("LAUNCH %d %d %a %a\n", tick, s->player, s->velocity, s->angle);
    allSendShotBegin(s);
}

static void finish(SimShot *s) {
    MIX(s->player);
    MIX(s->length);
    mix(s->dot, s->length * sizeof(*s->dot));
    allSendShotFinished(s);
}

#define allSendShotBegin begin
#define allSendShotFinished finish
#define playerJoin joinPlayer
#define playerLeave leavePlayer
#define updateAngle setAngle
#define updateVelocity setVelocity
#define stepSimulation advance
#include "simulation.c"
#undef stepSimulation
#undef updateVelocity
#undef updateAngle
#undef playerLeave
#undef playerJoin
#undef allSendShotBegin
#undef allSendShotFinished

void playerJoin(int p) {
    printf("ACTION %d J %d 0 0\n", tick, p);
    joinPlayer(p);
}
void playerLeave(int p) {
    printf("ACTION %d L %d 0 0\n", tick, p);
    leavePlayer(p);
}
void updateAngle(int p, double a, int ce) {
    printf("ACTION %d A %d %a %d\n", tick, p, a, ce);
    setAngle(p, a, ce);
}
void updateVelocity(int p, double v) {
    printf("ACTION %d V %d %a 0\n", tick, p, v);
    setVelocity(p, v);
}

void stepSimulation(void) {
    digest = UINT64_C(14695981039346656037);
    advance();
    MIX(timeRemain);
    MIX(mode);
    mix(planet, conf.numPlanets * sizeof(*planet));
    for (int i = 0; i < conf.maxPlayers; i++) {
        SimPlayer *p = player + i;
        MIX(p->active);
        if (!p->active) continue;
        MIX(p->currentShot); MIX(p->position);
        MIX(p->angle); MIX(p->velocity); MIX(p->energy); MIX(p->valid);
        MIX(p->deaths); MIX(p->kills); MIX(p->extrapoints); MIX(p->framesalive);
        for (int j = 0; j < conf.numShots; j++) {
            SimShot *s = p->shot + j;
            SimMissile *m = &s->missile;
            MIX(m->live);
            if (!m->live) continue;
            MIX(s->length); MIX(s->velocity); MIX(s->angle);
            MIX(m->position); MIX(m->speed); MIX(m->acceleration);
            MIX(m->leftSource); MIX(m->stale);
        }
    }
    printf("FRAME %d %016llx\n", tick++, (unsigned long long)digest);
}

#ifdef BRANCH_REPLAY
int main(int argc, char **argv) {
    config(&argc, argv);
    conf.seedGiven = 1;
    srand(conf.seed);
    initSimulation();
    const int end = (conf.startPause + conf.roundTime) * 60;
    char op;
    int t, p, ce;
    double v;
    while (scanf(" ACTION %d %c %d %la %d", &t, &op, &p, &v, &ce) == 5) {
        if (t >= end) break;
        if (t < tick || p < 0 || p >= conf.maxPlayers) return 1;
        while (tick < t) stepSimulation();
        switch (op) {
            case 'J': joinPlayer(p); updateName(p, "Replay"); break;
            case 'L': leavePlayer(p); break;
            case 'A': setAngle(p, v, ce); break;
            case 'V': setVelocity(p, v); break;
            default: return 1;
        }
    }
    while (tick < end) stepSimulation();
    return 0;
}
#endif
