import type * as Api from "../api.gen";

export const OpenAgain = ({ profiles }: { profiles: Api.Profile[] }) =>
  profiles.some(({ apps }) => apps.length > 0) && (
    <p className="text-hint text-muted-foreground">
      Apps that are open now get new logins only after you open them again.
    </p>
  );
