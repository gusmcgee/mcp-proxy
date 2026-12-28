import { useMutation } from "@tanstack/react-query";
import { useId } from "react";
import { queryClient } from "./api";

/**
 * A change that is sent once, however fast you press. `isPending` reaches the page a moment later, which is too late for
 * the second click of two.
 */
export function useSend(change: () => Promise<unknown>) {
  const mutationKey = [useId()];
  const { mutate, isPending, error } = useMutation({ mutationKey, mutationFn: change });
  function send() {
    if (queryClient.isMutating({ mutationKey }) === 0) mutate();
  }
  return { send, isPending, error };
}
