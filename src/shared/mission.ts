// miroir de rust/core/src/mission_store.rs
export const MAX_MISSION_NEED = 2000;

/** Mission en cours d'un étage : le besoin, et l'équipe habituelle mise de côté. */
export interface MissionState {
  need: string;
  parkedTeamId?: string;
  startedAt: string;
}
