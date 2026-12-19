// @generated
// This file was automatically generated and should not be edited.

import ApolloAPI

nonisolated protocol MoltisAPI_SelectionSet: ApolloAPI.SelectionSet & ApolloAPI.RootSelectionSet
where Schema == MoltisAPI.SchemaMetadata {}

nonisolated protocol MoltisAPI_InlineFragment: ApolloAPI.SelectionSet & ApolloAPI.InlineFragment
where Schema == MoltisAPI.SchemaMetadata {}

nonisolated protocol MoltisAPI_MutableSelectionSet: ApolloAPI.MutableRootSelectionSet
where Schema == MoltisAPI.SchemaMetadata {}

nonisolated protocol MoltisAPI_MutableInlineFragment: ApolloAPI.MutableSelectionSet & ApolloAPI.InlineFragment
where Schema == MoltisAPI.SchemaMetadata {}

extension MoltisAPI {
  typealias SelectionSet = MoltisAPI_SelectionSet

  typealias InlineFragment = MoltisAPI_InlineFragment

  typealias MutableSelectionSet = MoltisAPI_MutableSelectionSet

  typealias MutableInlineFragment = MoltisAPI_MutableInlineFragment

  nonisolated enum SchemaMetadata: ApolloAPI.SchemaMetadata {
    static let configuration: any ApolloAPI.SchemaConfiguration.Type = SchemaConfiguration.self

    private static let objectTypeMap: [String: ApolloAPI.Object] = [
      "AgentIdentity": MoltisAPI.Objects.AgentIdentity,
      "AgentMutation": MoltisAPI.Objects.AgentMutation,
      "AgentQuery": MoltisAPI.Objects.AgentQuery,
      "BoolResult": MoltisAPI.Objects.BoolResult,
      "ChannelInfo": MoltisAPI.Objects.ChannelInfo,
      "ChannelMutation": MoltisAPI.Objects.ChannelMutation,
      "ChannelOtpPending": MoltisAPI.Objects.ChannelOtpPending,
      "ChannelQuery": MoltisAPI.Objects.ChannelQuery,
      "ChannelSender": MoltisAPI.Objects.ChannelSender,
      "ChannelSendersResult": MoltisAPI.Objects.ChannelSendersResult,
      "CronJob": MoltisAPI.Objects.CronJob,
      "CronMutation": MoltisAPI.Objects.CronMutation,
      "CronQuery": MoltisAPI.Objects.CronQuery,
      "CronStatus": MoltisAPI.Objects.CronStatus,
      "HeartbeatConfig": MoltisAPI.Objects.HeartbeatConfig,
      "HeartbeatMutation": MoltisAPI.Objects.HeartbeatMutation,
      "HeartbeatQuery": MoltisAPI.Objects.HeartbeatQuery,
      "HeartbeatStatus": MoltisAPI.Objects.HeartbeatStatus,
      "McpQuery": MoltisAPI.Objects.McpQuery,
      "McpServer": MoltisAPI.Objects.McpServer,
      "MemoryQuery": MoltisAPI.Objects.MemoryQuery,
      "MemoryStatus": MoltisAPI.Objects.MemoryStatus,
      "ModelInfo": MoltisAPI.Objects.ModelInfo,
      "ModelQuery": MoltisAPI.Objects.ModelQuery,
      "MutationRoot": MoltisAPI.Objects.MutationRoot,
      "Project": MoltisAPI.Objects.Project,
      "ProjectMutation": MoltisAPI.Objects.ProjectMutation,
      "ProjectQuery": MoltisAPI.Objects.ProjectQuery,
      "ProviderMutation": MoltisAPI.Objects.ProviderMutation,
      "QueryRoot": MoltisAPI.Objects.QueryRoot,
      "SessionEntry": MoltisAPI.Objects.SessionEntry,
      "SessionQuery": MoltisAPI.Objects.SessionQuery,
      "SkillInfo": MoltisAPI.Objects.SkillInfo,
      "SkillsQuery": MoltisAPI.Objects.SkillsQuery,
      "StatusInfo": MoltisAPI.Objects.StatusInfo,
      "SystemMutation": MoltisAPI.Objects.SystemMutation,
      "UsageCost": MoltisAPI.Objects.UsageCost,
      "UsageQuery": MoltisAPI.Objects.UsageQuery,
      "UsageStatus": MoltisAPI.Objects.UsageStatus,
      "VoiceConfig": MoltisAPI.Objects.VoiceConfig,
      "VoiceQuery": MoltisAPI.Objects.VoiceQuery,
      "VoiceSttConfig": MoltisAPI.Objects.VoiceSttConfig,
      "VoiceTtsConfig": MoltisAPI.Objects.VoiceTtsConfig,
      "VoicewakeConfig": MoltisAPI.Objects.VoicewakeConfig,
      "VoicewakeMutation": MoltisAPI.Objects.VoicewakeMutation,
      "VoicewakeQuery": MoltisAPI.Objects.VoicewakeQuery
    ]

    static func objectType(forTypename typename: String) -> ApolloAPI.Object? {
      objectTypeMap[typename]
    }
  }

  nonisolated enum Objects {}
  nonisolated enum Interfaces {}
  nonisolated enum Unions {}

}