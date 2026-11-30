import { api } from "./api";
import { errorText, toast } from "./ui";

async function selection(pending: Promise<string | null>): Promise<string | null> {
  try {
    return await pending;
  } catch (error) {
    toast(errorText(error), "error");
    return null;
  }
}

export const pickRecording = () => selection(api.pickRecording());
export const pickExport = (name: string) => selection(api.pickExport(name));
