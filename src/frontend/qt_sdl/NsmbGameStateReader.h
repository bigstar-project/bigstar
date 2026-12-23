#ifndef NSMB_GAME_STATE_READER_H
#define NSMB_GAME_STATE_READER_H

#include "NsmbGameState.h"

#include <cstdint>
#include <vector>

namespace melonDS {
class NDS;
}

namespace NsmbMvlNetplay::Diagnostics {
struct DiagnosticFrameSnapshot;
struct DiagnosticPlayerSnapshot;
}

namespace NsmbMvlNetplay::GameStateReader {

struct ObjectScanSample {
  melonDS::u32 Found = 0;
  melonDS::u32 GUID = 0;
  melonDS::u32 Base = 0;
  melonDS::u32 Settings = 0;
  melonDS::u32 StateType = 0;
  melonDS::u32 Flags = 0;
  // Diagnostic only: Goomba's member-function state at StageEntity + 0x3F4.
  // Zero means unavailable; this is not the generic object lifecycle state.
  melonDS::u32 GoombaBehaviorFunctionRaw = 0;
  // Diagnostic only for Goomba/Koopa: US ROM update dispatcher at +0x340.
  // The actor-specific state function can remain unchanged during defeat.
  melonDS::u32 EntityUpdateStateFound = 0;
  melonDS::u32 EntityUpdateStateRaw = 0;
  // Read-only US ROM diagnostics for the NPC's last player intersection.
  // These are sampled after the frame, not a collision callback event log.
  melonDS::u32 NpcContactFound = 0;
  melonDS::u32 NpcCollidedGroupsRaw = 0;
  melonDS::u32 NpcPlayerContactXRaw = 0;
  melonDS::u32 NpcPlayerContactYRaw = 0;
  melonDS::u32 NpcContactPlayerRaw = 0;
  melonDS::u32 NpcStompTriggerRaw = 0;
  melonDS::u32 NpcStompSpecialRaw = 0;
  melonDS::u32 NpcStompGraceRaw = 0;
  melonDS::u32 NpcColliderCenterXRaw = 0;
  melonDS::u32 NpcColliderCenterYRaw = 0;
  melonDS::u32 NpcColliderHalfWidthRaw = 0;
  melonDS::u32 NpcColliderHalfHeightRaw = 0;
  // Item::switchState uses +0x53C and resets the byte at +0x5CD.
  melonDS::u32 ItemBehaviorFunctionRaw = 0;
  melonDS::u32 ItemBehaviorStepRaw = 0;
  melonDS::u32 ItemDirectionRaw = 0;
  melonDS::u32 ItemEmergenceTargetYRaw = 0;
  melonDS::u32 ItemKindRaw = 0;
  melonDS::u32 ItemRollingSuppressedRaw = 0;
  // KoopaTroopa state member function, step, shell mode and collision probes.
  // Diagnostic only; object ID and valid function must be checked by consumers.
  melonDS::u32 KoopaBehaviorFunctionRaw = 0;
  melonDS::u32 KoopaBehaviorStepRaw = 0;
  melonDS::u32 KoopaShellModeRaw = 0;
  melonDS::u32 KoopaDirectionRaw = 0;
  melonDS::u32 KoopaCollisionRaw = 0;
  // US ID267's solid Collider at +0x120 (not its rendered pipe bounds).
  melonDS::u32 SpawnPipeColliderFound = 0;
  melonDS::u32 SpawnPipeLeftRaw = 0;
  melonDS::u32 SpawnPipeTopRaw = 0;
  melonDS::u32 SpawnPipeRightRaw = 0;
  melonDS::u32 SpawnPipeBottomRaw = 0;
  melonDS::u32 SpawnPipeRegisteredRaw = 0;
  melonDS::u32 SpawnPipeHeightRaw = 0;
  melonDS::u32 SpawnPipeBehaviorRaw = 0;
  melonDS::u32 SpawnPipeTimerRaw = 0;
  melonDS::u32 SpawnPipeStepRaw = 0;
  melonDS::u32 PosX = 0;
  melonDS::u32 PosY = 0;
  melonDS::u32 PosZ = 0;
  melonDS::u32 PrevX = 0;
  melonDS::u32 PrevY = 0;
  melonDS::u32 PrevZ = 0;
  melonDS::u32 LastStepX = 0;
  melonDS::u32 LastStepY = 0;
  melonDS::u32 LastStepZ = 0;
  melonDS::u32 VelH = 0;
  melonDS::u32 TargetVelH = 0;
  melonDS::u32 AccelV = 0;
  melonDS::u32 TargetVelV = 0;
  melonDS::u32 AccelH = 0;
  melonDS::u32 VelX = 0;
  melonDS::u32 VelY = 0;
  melonDS::u32 VelZ = 0;
  melonDS::u32 TargetVelX = 0;
  melonDS::u32 TargetVelY = 0;
  melonDS::u32 TargetVelZ = 0;
};

struct PlayerActorScanSample {
  ObjectScanSample Actor0;
  ObjectScanSample Actor1;
};

// Observation-only US-ROM fields. Found=false means unavailable, not zero.
// These are current RAM values, not predictions of a future contact response.
struct PlayerContactRuntimeSample {
  bool Found = false;
  std::int16_t JumpDurationRaw = 0;
  std::int32_t GroundLossTimerRaw = 0; // Frames, not Q12.
  bool WallSlideTimersFound = false;
  std::uint8_t WallSlideLeftTimerRaw = 0, WallSlideRightTimerRaw = 0;
  std::int32_t ActiveCenterOffsetXRaw = 0; // Signed Q12, actor-relative.
  std::int32_t ActiveCenterOffsetYRaw = 0; // Signed Q12, actor-relative.
  std::uint16_t ColliderRotationRaw = 0;   // Distinct from turnAngle at +0xA2.
  std::int32_t TargetHorizontalVelocityRaw = 0; // Signed Q12; not actual vx.
};

struct ObjectPairScanSample {
  ObjectScanSample Left;
  ObjectScanSample Right;
};

struct ObjectLifecycleSummary {
  melonDS::u32 Total = 0;
  melonDS::u32 NotCreated = 0;
  melonDS::u32 Active = 0;
  melonDS::u32 Dead = 0;
  melonDS::u32 SkipUpdate = 0;
  melonDS::u32 SkipRender = 0;
  melonDS::u32 FirstNotCreatedID = 0;
  melonDS::u32 FirstNotCreatedBase = 0;
  melonDS::u32 FirstNotCreatedFlags = 0;
  melonDS::u32 SecondNotCreatedID = 0;
  melonDS::u32 SecondNotCreatedBase = 0;
  melonDS::u32 SecondNotCreatedFlags = 0;
  melonDS::u32 ActiveID[GameStateModel::kObjectTraceSlots]{};
  melonDS::u32 ActiveSettings[GameStateModel::kObjectTraceSlots]{};
  melonDS::u32 ActiveBase[GameStateModel::kObjectTraceSlots]{};
};

struct GameStateObjectScanEntry {
  ObjectScanSample Actor;
  melonDS::u32 Offset = 0;
  melonDS::u32 VTable = 0;
  melonDS::u16 ObjectID = 0;
  melonDS::u8 LifecycleState = 0;
  melonDS::u8 Type = 0;
  melonDS::u8 SkipFlags = 0;
};

struct GameStateObjectScanCache {
  std::vector<GameStateObjectScanEntry> Entries;
  ObjectLifecycleSummary Lifecycle;
};

constexpr std::size_t kWorldEffectWordCount = 43;

struct WorldEffectSlotSample {
  melonDS::u32 Found = 0;
  melonDS::u32 Base = 0;
  melonDS::u32 VTable = 0;
  melonDS::u32 Words[kWorldEffectWordCount]{};
};

class ScopedGameStateObjectScanCache {
public:
  explicit ScopedGameStateObjectScanCache(
      const GameStateObjectScanCache &cache);
  ~ScopedGameStateObjectScanCache();

  ScopedGameStateObjectScanCache(const ScopedGameStateObjectScanCache &) =
      delete;
  ScopedGameStateObjectScanCache &
  operator=(const ScopedGameStateObjectScanCache &) = delete;

private:
  const GameStateObjectScanCache *Previous;
};

GameStateObjectScanCache BuildGameStateObjectScanCache(melonDS::NDS *nds);
bool HasActiveObjectScanCache();
melonDS::u32 FindObjectBaseByID(melonDS::NDS *nds, melonDS::u16 objectID);
ObjectScanSample FindVsBattleStarCandidate(melonDS::NDS *nds);
ObjectScanSample FindObjectByIDAndSettings(melonDS::NDS *nds,
                                           melonDS::u16 expectedObjectID,
                                           melonDS::u32 expectedSettings);
ObjectScanSample FindObjectByID(melonDS::NDS *nds,
                                melonDS::u16 expectedObjectID);
ObjectScanSample FindObjectByIDAndSettingsLoose(melonDS::NDS *nds,
                                                melonDS::u16 expectedObjectID,
                                                melonDS::u32 expectedSettings);
ObjectPairScanSample FindObjectPairByIDSortedX(melonDS::NDS *nds,
                                               melonDS::u16 expectedObjectID);
PlayerActorScanSample FindPlayerActors(melonDS::NDS *nds);
bool ReadPlayerActorByBase(melonDS::NDS *nds, melonDS::u32 base,
                           melonDS::u32 expectedGUID, ObjectScanSample &actor);
melonDS::u32 FindCachedObjectBaseByID(melonDS::u16 objectID);
bool ReadObjectByBase(melonDS::NDS *nds, melonDS::u32 base,
                      melonDS::u32 expectedGUID, melonDS::u16 expectedObjectID,
                      melonDS::u32 expectedSettings, ObjectScanSample &actor);
std::vector<ObjectScanSample> FindActiveObjectsByIDAndSettings(
    melonDS::NDS *nds, melonDS::u16 expectedObjectID,
    melonDS::u32 expectedSettings, bool includeStateType2 = false);
ObjectScanSample FindNewestActiveObjectByIDAndSettings(
    melonDS::NDS *nds, melonDS::u16 expectedObjectID,
    melonDS::u32 expectedSettings, bool includeStateType2 = false);
ObjectLifecycleSummary SummarizeObjectLifecycle(melonDS::NDS *nds);
ObjectScanSample GetPlayerActorCached(
    int instanceID, int player, melonDS::NDS *nds,
    GameStateModel::StateSyncRuntime &runtime);
void ReadDiagnosticFrameSnapshot(
    melonDS::NDS *nds, Diagnostics::DiagnosticFrameSnapshot &snapshot);
void ReadDiagnosticPlayerSnapshot(
    int instanceID, melonDS::u32 frame, melonDS::NDS *nds, int player,
    GameStateModel::StateSyncRuntime &runtime,
    Diagnostics::DiagnosticPlayerSnapshot &snapshot);
bool ReadWorldEffectSlot(melonDS::NDS *nds, melonDS::u32 base,
                         WorldEffectSlotSample &slot);
void ReadCoreState(melonDS::NDS *nds, GameStateModel::GameStateSample &sample);
void ReadBattleStarState(melonDS::NDS *nds,
                         GameStateModel::GameStateSample &sample);
void ReadPlayerAndCameraGlobals(melonDS::NDS *nds,
                                GameStateModel::GameStateSample &sample);
void ReadMvlGlobals(melonDS::NDS *nds, GameStateModel::GameStateSample &sample);
void ReadStageObjectState(melonDS::NDS *nds, melonDS::u32 stageSceneSettings,
                          GameStateModel::GameStateSample &sample);
void ReadProjectileGlobals(melonDS::NDS *nds,
                           GameStateModel::GameStateSample &sample);
void CopyPlayerActor(const ObjectScanSample &actor,
                     GameStateModel::GameStateSample &sample, int player);
void ReadPlayerTileDamage(melonDS::NDS *nds, const ObjectScanSample &actor,
                          GameStateModel::GameStateSample &sample, int player);
void ReadPlayerTransitionState(melonDS::NDS *nds, const ObjectScanSample &actor,
                               GameStateModel::GameStateSample &sample,
                               int player);
void ReadPlayerBaseRuntimeState(melonDS::NDS *nds,
                                const ObjectScanSample &actor,
                                GameStateModel::GameStateSample &sample,
                                int player);
GameStateModel::PlayerCollisionMgrSample
ReadPlayerCollisionMgrSample(melonDS::NDS *nds, const ObjectScanSample &actor);
GameStateModel::PlayerHitboxSample
ReadPlayerHitboxSample(melonDS::NDS *nds, const ObjectScanSample &actor);
PlayerContactRuntimeSample
ReadPlayerContactRuntimeSample(melonDS::NDS *nds,
                               const ObjectScanSample &actor);
GameStateModel::AIPlayerTileProbeSample
ReadAIPlayerTileProbeSample(melonDS::NDS *nds, const ObjectScanSample &actor);

melonDS::u64 HashNDS(melonDS::NDS *nds);
melonDS::u64 HashFramebuffers(melonDS::NDS *nds);
melonDS::u64 HashMainRAMRange(melonDS::NDS *nds, melonDS::u32 address,
                              melonDS::u32 length);

} // namespace NsmbMvlNetplay::GameStateReader

#endif
